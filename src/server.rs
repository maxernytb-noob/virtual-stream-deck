//! Tiny HTTP server for the phone, std only. One short-lived thread per request;
//! event streams stay open as TcpStreams in `Shared::sse`.

use crate::config::{add_sound, sounds_dir};
use crate::engine::{notify, Cmd, Shared, SharedRef};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 4848;

/// 4848; debug builds take VSD_PORT so a test copy can run beside the real app.
pub fn port() -> u16 {
    if cfg!(debug_assertions) {
        if let Some(p) = std::env::var("VSD_PORT").ok().and_then(|v| v.parse().ok()) {
            return p;
        }
    }
    DEFAULT_PORT
}
const MAX_UPLOAD: usize = 60 * 1024 * 1024;

const PHONE_HTML: &[u8] = include_bytes!("../assets/phone.html");
const ASSETS: &[(&str, &str, &[u8])] = &[
    ("/renderer/phone.js", "text/javascript", include_bytes!("../assets/phone.js")),
    ("/renderer/ui.css", "text/css", include_bytes!("../assets/ui.css")),
    ("/renderer/tokens.css", "text/css", include_bytes!("../assets/tokens.css")),
    ("/renderer/base.css", "text/css", include_bytes!("../assets/base.css")),
];
const FONTS: &[(&str, &[u8])] = &[
    ("figtree-latin-400-normal.woff2", include_bytes!("../assets/fonts/figtree-latin-400-normal.woff2")),
    ("figtree-latin-ext-400-normal.woff2", include_bytes!("../assets/fonts/figtree-latin-ext-400-normal.woff2")),
    ("figtree-latin-500-normal.woff2", include_bytes!("../assets/fonts/figtree-latin-500-normal.woff2")),
    ("figtree-latin-ext-500-normal.woff2", include_bytes!("../assets/fonts/figtree-latin-ext-500-normal.woff2")),
    ("instrument-sans-latin-400-normal.woff2", include_bytes!("../assets/fonts/instrument-sans-latin-400-normal.woff2")),
    ("instrument-sans-latin-ext-400-normal.woff2", include_bytes!("../assets/fonts/instrument-sans-latin-ext-400-normal.woff2")),
    ("instrument-sans-latin-500-normal.woff2", include_bytes!("../assets/fonts/instrument-sans-latin-500-normal.woff2")),
    ("instrument-sans-latin-ext-500-normal.woff2", include_bytes!("../assets/fonts/instrument-sans-latin-ext-500-normal.woff2")),
];

/// The Android app's APK, always the newest release.
pub const APP_DOWNLOAD: &str = "https://github.com/maxernytb-noob/virtual-stream-deck/releases/latest/download/VirtualStreamDeck.apk";
/// UDP port where the paired app asks "where are you?" after the PC's address changed.
pub const DISCOVERY_PORT: u16 = 4849;

pub fn spawn(shared: SharedRef, tx: Sender<Cmd>) -> Result<(), String> {
    let listener = TcpListener::bind(("0.0.0.0", port())).map_err(|e| e.to_string())?;
    // Reply to the app's broadcast with our HTTP port; the app then proves the pairing with its token over HTTP.
    if let Ok(udp) = std::net::UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        std::thread::spawn(move || {
            let mut buf = [0u8; 16];
            while let Ok((n, from)) = udp.recv_from(&mut buf) {
                if &buf[..n] == b"VSD?" {
                    let _ = udp.send_to(format!("VSD! {}", port()).as_bytes(), from);
                }
            }
        });
    }
    let s2 = shared.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (sh, tx) = (shared.clone(), tx.clone());
            std::thread::spawn(move || {
                let _ = handle(stream, &sh, &tx);
            });
        }
    });
    // Keep phone connections alive through Wi-Fi power saving and proxies.
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(20));
        let mut sh = s2.lock().unwrap();
        sh.sse.retain_mut(|c| c.write_all(b": ping\n\n").is_ok());
    });
    Ok(())
}

/// The address a phone on the same network should use (the interface of the default route).
pub fn lan_ip() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?; // no packet is sent; this only picks the route
    Some(s.local_addr().ok()?.ip().to_string())
}

pub fn public_state(sh: &Shared) -> String {
    use serde_json::json;
    json!({
        "boards": sh.cfg.boards.iter().map(|b| json!({
            "id": b.id, "name": b.name,
            "sounds": b.sounds.iter().map(|s| json!({"id": s.id, "name": s.name, "hotkey": s.hotkey, "image": s.image, "action": s.action})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "playing": sh.playing.iter().collect::<Vec<_>>(),
        "monitorOn": sh.cfg.settings.monitor_on,
        "micOn": sh.cfg.settings.mic_on,
        "lang": sh.cfg.settings.lang,
        "accent": sh.cfg.settings.accent,
    })
    .to_string()
}

pub fn broadcast(sh: &mut Shared) {
    if sh.sse.is_empty() {
        return;
    }
    let msg = format!("data: {}\n\n", public_state(sh));
    sh.sse.retain_mut(|c| c.write_all(msg.as_bytes()).is_ok());
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                let hex = |c: u8| (c as char).to_digit(16).unwrap() as u8;
                out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query<'a>(q: &'a str, key: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then(|| pct_decode(v))
    })
}

fn respond(s: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "Error",
    };
    write!(s, "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)
}

fn json_err(s: &mut TcpStream, code: u16, msg: &str) -> std::io::Result<()> {
    respond(s, code, "application/json", serde_json::json!({ "error": msg }).to_string().as_bytes())
}

fn handle(mut stream: TcpStream, shared: &SharedRef, tx: &Sender<Cmd>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));

    // A second launch of the exe asks us to come forward. Loopback only: the phone must not pop windows.
    if method == "GET" && path == "/show" && stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        crate::tray::show();
        return respond(&mut stream, 200, "text/plain", b"");
    }
    if method == "GET" && (path == "/" || path == "/phone") {
        return respond(&mut stream, 200, "text/html; charset=utf-8", PHONE_HTML);
    }
    if method == "GET" && !path.starts_with("/api/") {
        if let Some((_, ct, body)) = ASSETS.iter().find(|(p, ..)| *p == path) {
            return respond(&mut stream, 200, ct, body);
        }
        let name = path.rsplit('/').next().unwrap_or("");
        if path.starts_with("/node_modules/@fontsource/") {
            if let Some((_, body)) = FONTS.iter().find(|(n, _)| *n == name) {
                return respond(&mut stream, 200, "font/woff2", body);
            }
        }
        return respond(&mut stream, 404, "text/plain", b"");
    }

    // Everything under /api needs the token from the QR code.
    let (token, t) = {
        let sh = shared.lock().unwrap();
        (sh.cfg.token.clone(), crate::i18n::tr(&sh.cfg.settings.lang))
    };
    if query(q, "t").as_deref() != Some(token.as_str()) {
        return json_err(&mut stream, 401, t.err_bad_link);
    }

    match (method.as_str(), path) {
        ("GET", "/api/events") => {
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n")?;
            let mut sh = shared.lock().unwrap();
            write!(stream, "data: {}\n\n", public_state(&sh))?;
            stream.set_write_timeout(Some(Duration::from_secs(2)))?;
            sh.sse.push(stream);
            Ok(())
        }
        ("GET", "/api/ping") => respond(&mut stream, 200, "application/json", b"{}"),
        ("GET", "/api/image") => {
            let file = query(q, "id").and_then(|id| shared.lock().unwrap().cfg.find(&id).and_then(|s| s.image.clone()));
            match file.and_then(|f| std::fs::read(sounds_dir().join(f)).ok()) {
                Some(bytes) => respond(&mut stream, 200, "image/jpeg", &bytes),
                None => respond(&mut stream, 404, "text/plain", b""),
            }
        }
        ("POST", "/api/upload") => {
            if len > MAX_UPLOAD {
                return json_err(&mut stream, 413, t.err_too_big);
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body)?;
            let name = query(q, "name").unwrap_or_else(|| "sound.mp3".into());
            let board = query(q, "board").unwrap_or_default();
            let mut sh = shared.lock().unwrap();
            match add_sound(&mut sh.cfg, &board, &name, &body) {
                Ok(id) => {
                    let file = sh.cfg.find(&id).map(|s| s.file.clone()).unwrap_or_default();
                    notify(&mut sh);
                    drop(sh);
                    let _ = tx.send(Cmd::Load(file));
                    respond(&mut stream, 200, "application/json", serde_json::json!({ "id": id }).to_string().as_bytes())
                }
                Err(e) => json_err(&mut stream, 400, &e),
            }
        }
        ("POST", p) => {
            let mut body = vec![0u8; len.min(10_000)];
            reader.read_exact(&mut body)?;
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let cmd = match p {
                "/api/play" => v["id"].as_str().map(|id| Cmd::Play(id.to_string())),
                "/api/stop" => Some(Cmd::StopAll),
                "/api/toggle" => match v["key"].as_str() {
                    Some("micOn") => Some(Cmd::ToggleMic),
                    Some("monitorOn") => Some(Cmd::ToggleMonitor),
                    _ => None,
                },
                _ => None,
            };
            match cmd {
                Some(c) => {
                    let _ = tx.send(c);
                    respond(&mut stream, 200, "application/json", b"{}")
                }
                None => json_err(&mut stream, 404, t.err_unknown),
            }
        }
        _ => json_err(&mut stream, 404, t.err_unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_query_values() {
        assert_eq!(pct_decode("Ba%20dum+tss.mp3"), "Ba dum tss.mp3");
        assert_eq!(pct_decode("%C5%BEirafa"), "žirafa");
        assert_eq!(pct_decode("100%"), "100%");
        assert_eq!(pct_decode("%4"), "%4");
        assert_eq!(query("t=abc&name=a%2Bb", "name").as_deref(), Some("a+b"));
    }
}
