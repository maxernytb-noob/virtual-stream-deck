//! Machined controls painted by hand: pills, pads, faders, switches.
//! Palette is the Ribbon theme, "two in the morning" colourway (blue-black night, one amber signal).

use eframe::egui::epaint::{Mesh, Shadow};
use eframe::egui::text::LayoutJob;
use std::sync::atomic::{AtomicU32, Ordering};
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui};

pub const PAPER: Color32 = Color32::from_rgb(8, 11, 20);
pub const PAPER2: Color32 = Color32::from_rgb(13, 17, 28);
pub const PAPER3: Color32 = Color32::from_rgb(19, 24, 36);
pub const BAND: Color32 = Color32::from_rgb(14, 20, 33);
pub const WELL: Color32 = Color32::from_rgb(3, 5, 11);
pub const RULE: Color32 = Color32::from_rgb(34, 40, 55);
pub const RULE2: Color32 = Color32::from_rgb(24, 29, 42);
pub const INK: Color32 = Color32::from_rgb(237, 233, 225);
pub const INK2: Color32 = Color32::from_rgb(212, 207, 198);
pub const MUTED: Color32 = Color32::from_rgb(160, 168, 186);
pub const METAL_HI: Color32 = Color32::from_rgb(86, 91, 101);
pub const METAL_LO: Color32 = Color32::from_rgb(41, 45, 54);
pub const ERROR: Color32 = Color32::from_rgb(214, 72, 60);
pub const CREAM: Color32 = Color32::from_rgb(243, 239, 230);
pub const QR_INK: Color32 = Color32::from_rgb(11, 14, 22);

// ---------- accent: the one lit colour, user-selectable ----------

pub const DEFAULT_ACCENT: &str = "#F0BD82";
/// (hex, English name, Czech name)
pub const PRESETS: &[(&str, &str, &str)] = &[
    ("#F0BD82", "Amber", "Jantar"),
    ("#FF8A5B", "Ember", "Žhavá"),
    ("#FF8FA3", "Rose", "Růžová"),
    ("#B79CFF", "Violet", "Fialová"),
    ("#7CC4FF", "Sky", "Nebe"),
    ("#5FD3C6", "Teal", "Tyrkys"),
    ("#B8E06A", "Lime", "Limetka"),
    ("#E9E4DA", "Bone", "Kost"),
];

static ACCENT_RGB: AtomicU32 = AtomicU32::new(0xF0BD82);

pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

pub fn set_accent(hex: &str) {
    ACCENT_RGB.store(parse_hex(hex).unwrap_or(0xF0BD82), Ordering::Relaxed);
}

pub fn accent() -> Color32 {
    let v = ACCENT_RGB.load(Ordering::Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub fn accent_hi() -> Color32 {
    lerp(accent(), Color32::WHITE, 0.22)
}
pub fn accent_soft() -> Color32 {
    lerp(PAPER, accent(), 0.32)
}
/// Text on the accent: dark on light accents, light on dark ones.
pub fn accent_ink() -> Color32 {
    let a = accent();
    let lum = 0.2126 * a.r() as f32 + 0.7152 * a.g() as f32 + 0.0722 * a.b() as f32;
    if lum > 140.0 { lerp(Color32::BLACK, a, 0.16) } else { INK }
}
pub fn accent_glow(alpha: u8) -> Color32 {
    let a = accent();
    Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), alpha)
}

pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

fn rrect_points(rect: Rect, r: f32) -> Vec<Pos2> {
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (rect.right_bottom() + vec2(-r, -r), 0.0f32),
        (rect.left_bottom() + vec2(r, -r), 90.0),
        (rect.left_top() + vec2(r, r), 180.0),
        (rect.right_top() + vec2(-r, r), 270.0),
    ];
    let mut pts = Vec::with_capacity(28);
    for (c, a0) in corners {
        for k in 0..=6 {
            let a = (a0 + k as f32 * 15.0).to_radians();
            pts.push(c + vec2(a.cos(), a.sin()) * r);
        }
    }
    pts
}

/// Rounded rect filled by a colour that depends on y (a fan mesh; exact for linear gradients).
fn fill_rrect(p: &Painter, rect: Rect, r: f32, color_at: impl Fn(f32) -> Color32) {
    let pts = rrect_points(rect, r);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color_at(0.5));
    for pt in &pts {
        mesh.colored_vertex(*pt, color_at((pt.y - rect.top()) / rect.height()));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(Shape::mesh(mesh));
}

pub fn grad_rrect(p: &Painter, rect: Rect, r: f32, top: Color32, bottom: Color32) {
    fill_rrect(p, rect, r, |t| lerp(top, bottom, t));
}

pub fn vgradient(p: &Painter, rect: Rect, _r: f32, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}

fn shadow(p: &Painter, rect: Rect, r: f32, strength: u8) {
    let s = Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(strength) };
    p.add(s.as_shape(rect, CornerRadius::same(r as u8)));
}

fn focus_ring(p: &Painter, rect: Rect, r: f32) {
    p.rect_stroke(rect.expand(3.0), r + 3.0, Stroke::new(2.0, accent()), StrokeKind::Outside);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Normal,
    Primary,
    Quiet,
    On,
    Danger,
}

pub fn pill(ui: &mut Ui, text: &str, look: Look, big: bool, enabled: bool) -> Response {
    let font = FontId::new(if big { 15.0 } else { 14.0 }, semibold());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER);
    let h = if big { 52.0 } else { 40.0 };
    let pad = if big { 24.0 } else { 16.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + pad * 2.0, h), if enabled { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
        let down = enabled && resp.is_pointer_button_down_on();
        let hovered = enabled && resp.hovered();
        let rect = rect.translate(vec2(0.0, if down { 1.0 } else { 0.0 }));
        let r = h / 2.0;
        let text_color = match look {
            Look::Primary => accent_ink(),
            Look::Quiet if !hovered => MUTED,
            _ => INK,
        };
        if look == Look::Quiet {
            if hovered {
                p.rect_stroke(rect, r, Stroke::new(1.0, RULE), StrokeKind::Inside);
            }
        } else {
            if !down && enabled {
                shadow(p, rect, r, 110);
            }
            let (top, bottom, border) = match look {
                Look::Primary => (accent_hi(), accent(), if hovered { INK } else { accent() }),
                Look::On => (accent_soft(), accent_soft(), accent()),
                Look::Danger if hovered => (PAPER3, PAPER2, ERROR),
                _ => (PAPER3, PAPER2, if hovered { MUTED } else { RULE }),
            };
            grad_rrect(p, rect, r, fade(top), fade(bottom));
            p.rect_stroke(rect, r, Stroke::new(1.0, fade(border)), StrokeKind::Inside);
        }
        p.galley(rect.center() - galley.size() / 2.0, galley, fade(text_color));
        if resp.has_focus() {
            focus_ring(p, rect, r);
        }
    }
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

pub fn tab(ui: &mut Ui, text: &str, selected: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::new(13.5, semibold()), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 32.0, 36.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 18.0, PAPER3);
        p.rect_stroke(rect, 18.0, Stroke::new(1.0, RULE), StrokeKind::Inside);
    }
    let c = if selected || resp.hovered() { INK } else { MUTED };
    p.galley(rect.center() - galley.size() / 2.0, galley, c);
    if resp.has_focus() {
        focus_ring(p, rect, 18.0);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn switch(ui: &mut Ui, on: &mut bool, enabled: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let p = ui.painter();
    p.rect_filled(rect, 12.0, fade(if *on { accent_soft() } else { WELL }));
    p.rect_stroke(rect, 12.0, Stroke::new(1.0, fade(RULE)), StrokeKind::Inside);
    let x = if *on { rect.right() - 12.0 } else { rect.left() + 12.0 };
    p.circle_filled(pos2(x, rect.center().y), 9.0, fade(if *on { accent() } else { METAL_HI }));
    if resp.has_focus() {
        focus_ring(p, rect, 12.0);
    }
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

fn knurled_cap(p: &Painter, cap: Rect, vertical_lines: bool, enabled: bool) {
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    shadow(p, cap, 5.0, 150);
    grad_rrect(p, cap, 5.0, fade(METAL_HI), fade(METAL_LO));
    let grip = Color32::from_white_alpha(16);
    if vertical_lines {
        let mut x = cap.left() + 3.0;
        while x < cap.right() - 3.0 {
            p.line_segment([pos2(x, cap.top() + 3.0), pos2(x, cap.bottom() - 3.0)], Stroke::new(1.0, grip));
            x += 3.0;
        }
        p.line_segment([pos2(cap.center().x, cap.top() + 2.0), pos2(cap.center().x, cap.bottom() - 2.0)], Stroke::new(2.0, fade(accent())));
    } else {
        let mut y = cap.top() + 3.0;
        while y < cap.bottom() - 3.0 {
            p.line_segment([pos2(cap.left() + 3.0, y), pos2(cap.right() - 3.0, y)], Stroke::new(1.0, grip));
            y += 3.0;
        }
        p.line_segment([pos2(cap.left() + 2.0, cap.center().y), pos2(cap.right() - 2.0, cap.center().y)], Stroke::new(2.0, fade(accent())));
    }
    p.rect_stroke(cap, 5.0, Stroke::new(1.0, Color32::from_black_alpha(160)), StrokeKind::Inside);
}

fn fader_keys(ui: &Ui, resp: &mut Response, value: &mut f32, max: f32, up: egui::Key, down: egui::Key) {
    if resp.has_focus() {
        let step = max / 50.0;
        let (u, d) = ui.input(|i| (i.key_pressed(up), i.key_pressed(down)));
        if u || d {
            *value = (*value + if u { step } else { -step }).clamp(0.0, max);
            resp.mark_changed();
        }
    }
}

/// Vertical fader in a recessed bed. `value` runs 0..max.
pub fn vfader(ui: &mut Ui, value: &mut f32, max: f32, enabled: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(44.0, 150.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let (top, bot) = (rect.top() + 11.0, rect.bottom() - 11.0);
    if enabled && resp.is_pointer_button_down_on() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let v = ((bot - pos.y) / (bot - top)).clamp(0.0, 1.0) * max;
            if v != *value {
                *value = v;
                resp.mark_changed();
            }
        }
    }
    fader_keys(ui, &mut resp, value, max, egui::Key::ArrowUp, egui::Key::ArrowDown);
    let p = ui.painter();
    let cx = rect.center().x;
    for k in 0..=10 {
        let y = bot - (bot - top) * k as f32 / 10.0;
        for dx in [-17.0, 11.0] {
            p.line_segment([pos2(cx + dx, y), pos2(cx + dx + 6.0, y)], Stroke::new(1.0, RULE));
        }
    }
    let y = bot - (*value / max).clamp(0.0, 1.0) * (bot - top);
    p.rect_filled(Rect::from_min_max(pos2(cx - 3.0, top - 3.0), pos2(cx + 3.0, bot + 3.0)), 3.0, Color32::from_rgb(0, 1, 5));
    let fill = if enabled { accent() } else { accent_soft() };
    p.rect_filled(Rect::from_min_max(pos2(cx - 3.0, y), pos2(cx + 3.0, bot + 3.0)), 3.0, fill);
    knurled_cap(p, Rect::from_center_size(pos2(cx, y), vec2(38.0, 22.0)), false, enabled);
    if resp.has_focus() {
        focus_ring(p, Rect::from_center_size(pos2(cx, y), vec2(38.0, 22.0)), 5.0);
    }
    resp
}

pub fn hfader(ui: &mut Ui, value: &mut f32, max: f32, width: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click_and_drag());
    let (l, r) = (rect.left() + 11.0, rect.right() - 11.0);
    if resp.is_pointer_button_down_on() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let v = ((pos.x - l) / (r - l)).clamp(0.0, 1.0) * max;
            if v != *value {
                *value = v;
                resp.mark_changed();
            }
        }
    }
    fader_keys(ui, &mut resp, value, max, egui::Key::ArrowRight, egui::Key::ArrowLeft);
    let p = ui.painter();
    let cy = rect.center().y;
    let x = l + (*value / max).clamp(0.0, 1.0) * (r - l);
    p.rect_filled(Rect::from_min_max(pos2(l - 3.0, cy - 3.0), pos2(r + 3.0, cy + 3.0)), 3.0, WELL);
    p.rect_filled(Rect::from_min_max(pos2(l - 3.0, cy - 3.0), pos2(x, cy + 3.0)), 3.0, accent());
    let cap = Rect::from_center_size(pos2(x, cy), vec2(22.0, 30.0));
    knurled_cap(p, cap, true, true);
    if resp.has_focus() {
        focus_ring(p, cap, 5.0);
    }
    resp
}

/// The signature object: a machined key with an amber index that lights while the sound plays.
#[allow(clippy::too_many_arguments)]
pub fn pad(ui: &mut Ui, rect: Rect, id: Id, name: &str, key: &str, playing: bool, selected: bool, tex: Option<&egui::TextureHandle>) -> Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let down = resp.is_pointer_button_down_on();
    let rect = rect.translate(vec2(0.0, if down { 2.0 } else { 0.0 }));
    let r = 14.0;
    if !down {
        shadow(p, rect, r, 140);
    }
    if let Some(t) = tex {
        let [tw, th] = t.resolution();
        let (ta, ra) = (tw as f32 / th as f32, rect.width() / rect.height());
        let uv = if ta > ra {
            let u = ra / ta;
            Rect::from_min_max(pos2((1.0 - u) / 2.0, 0.0), pos2((1.0 + u) / 2.0, 1.0))
        } else {
            let v = ta / ra;
            Rect::from_min_max(pos2(0.0, (1.0 - v) / 2.0), pos2(1.0, (1.0 + v) / 2.0))
        };
        egui::Image::from_texture(t).uv(uv).corner_radius(CornerRadius::same(r as u8)).paint_at(ui, rect);
        // Darken top and bottom so the name and the index stay readable on any picture.
        fill_rrect(p, rect, r, |t| Color32::from_black_alpha((((t - 0.5).abs() * 2.0 - 0.25).max(0.0) / 0.75 * 210.0) as u8));
    } else {
        grad_rrect(p, rect, r, METAL_HI, METAL_LO);
        let grip = Color32::from_white_alpha(5);
        let mut y = rect.top() + 4.0;
        while y < rect.bottom() - 2.0 {
            let d = if y < rect.top() + r { rect.top() + r - y } else if y > rect.bottom() - r { y - (rect.bottom() - r) } else { 0.0 };
            let inset = r - (r * r - d * d).max(0.0).sqrt() + 1.0;
            p.line_segment([pos2(rect.left() + inset, y), pos2(rect.right() - inset, y)], Stroke::new(1.0, grip));
            y += 4.0;
        }
        p.line_segment([pos2(rect.left() + r, rect.top() + 1.0), pos2(rect.right() - r, rect.top() + 1.0)], Stroke::new(1.0, Color32::from_white_alpha(28)));
    }
    let border = if playing { accent() } else if resp.hovered() { MUTED } else { RULE };
    p.rect_stroke(rect, r, Stroke::new(1.0, border), StrokeKind::Inside);
    if selected || resp.has_focus() {
        focus_ring(p, rect.expand(1.0), r + 1.0);
    }

    let mut job = LayoutJob::simple(name.to_string(), FontId::new(19.0, display()), INK, rect.width() - 32.0);
    job.wrap.max_rows = 3;
    p.galley(rect.min + vec2(16.0, 12.0), p.layout_job(job), INK);

    if !key.is_empty() {
        let mut job = LayoutJob::simple(key.to_string(), FontId::new(12.0, semibold()), MUTED, rect.width() - 72.0);
        job.wrap.max_rows = 1;
        let g = p.layout_job(job);
        p.galley(pos2(rect.left() + 16.0, rect.bottom() - 16.0 - g.size().y), g, MUTED);
    }
    let index = Rect::from_min_size(pos2(rect.right() - 44.0, rect.bottom() - 20.0), vec2(28.0, 3.0));
    if playing {
        for i in 1..=3 {
            p.rect_filled(index.expand(i as f32 * 2.0), 4.0, accent_glow(46 / i));
        }
        p.rect_filled(index, 2.0, accent());
    } else {
        p.rect_filled(index, 2.0, WELL);
    }
    resp
}

/// The app's mark in the title bar: a tiny machined key with its lit index.
pub fn app_mark(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let p = ui.painter();
    grad_rrect(p, rect, 5.0, METAL_HI, METAL_LO);
    p.rect_stroke(rect, 5.0, Stroke::new(1.0, RULE), StrokeKind::Inside);
    let index = Rect::from_min_size(pos2(rect.right() - 12.0, rect.bottom() - 6.0), vec2(8.0, 2.0));
    p.rect_filled(index.expand(2.0), 2.0, accent_glow(40));
    p.rect_filled(index, 1.0, accent());
}

#[derive(Clone, Copy, PartialEq)]
pub enum WinButton {
    Minimize,
    Maximize,
    Restore,
    Close,
    Settings,
}

/// Window controls at the right edge of the title bar, full bar height like Windows' own.
pub fn window_button(ui: &mut Ui, kind: WinButton) -> Response {
    let h = ui.available_height();
    let (rect, resp) = ui.allocate_exact_size(vec2(48.0, h), Sense::click());
    let p = ui.painter();
    let hovered = resp.hovered();
    if hovered {
        let bg = if kind == WinButton::Close { ERROR } else { Color32::from_white_alpha(14) };
        p.rect_filled(rect, 0.0, bg);
    }
    let c = rect.center();
    let ink = Stroke::new(1.2, if hovered { INK } else { MUTED });
    match kind {
        WinButton::Minimize => {
            p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], ink);
        }
        WinButton::Maximize => {
            p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 2.0, ink, StrokeKind::Middle);
        }
        WinButton::Restore => {
            p.rect_stroke(Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(8.0, 8.0)), 2.0, ink, StrokeKind::Middle);
            p.line_segment([c + vec2(-3.5, -4.5), c + vec2(4.5, -4.5)], ink);
            p.line_segment([c + vec2(4.5, -4.5), c + vec2(4.5, 3.5)], ink);
        }
        WinButton::Close => {
            p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], ink);
            p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], ink);
        }
        WinButton::Settings => {
            // A gear: ring plus eight teeth.
            p.circle_stroke(c, 4.0, ink);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 5.5, c + d * 8.0], Stroke::new(2.2, ink.color));
            }
        }
    }
    if resp.has_focus() {
        p.rect_stroke(rect.shrink(3.0), 4.0, Stroke::new(2.0, accent()), StrokeKind::Inside);
    }
    resp
}

/// A frameless window has no OS resize borders, so the outer 6 px act as them.
pub fn resize_edges(ctx: &egui::Context) {
    use egui::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let r = ctx.content_rect();
    let m = 6.0;
    let (l, rt, t, b) = (pos.x < r.left() + m, pos.x > r.right() - m, pos.y < r.top() + m, pos.y > r.bottom() - m);
    let dir = match (l, rt, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeNwSe)),
        (true, ..) => Some((D::West, CursorIcon::ResizeHorizontal)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeVertical)),
        _ => None,
    };
    if let Some((d, icon)) = dir {
        ctx.set_cursor_icon(icon);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

/// Hairline around the frameless window so it does not melt into dark desktops.
pub fn window_border(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("window-border")));
    p.rect_stroke(ctx.content_rect(), 0.0, Stroke::new(1.0, RULE), StrokeKind::Inside);
}

pub fn add_tile(ui: &mut Ui, rect: Rect, id: &str, title: &str, sub: &str) -> Response {
    let resp = ui.interact(rect, Id::unique(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let hovered = resp.hovered();
    p.rect_stroke(rect, 14.0, Stroke::new(1.0, if hovered { MUTED } else { RULE }), StrokeKind::Inside);
    let c = if hovered { INK } else { INK2 };
    p.text(rect.center() - vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, title, FontId::new(15.0, semibold()), c);
    p.text(rect.center() + vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, sub, FontId::new(12.0, FontFamily::Proportional), MUTED);
    if resp.has_focus() {
        focus_ring(p, rect, 14.0);
    }
    resp
}

/// A round colour chip for the accent picker; `on` draws the selected ring.
pub fn swatch(ui: &mut Ui, rgb: u32, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let col = Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    let c = rect.center();
    if on || resp.has_focus() {
        p.circle_stroke(c, 17.0, Stroke::new(2.0, INK));
    } else if resp.hovered() {
        p.circle_stroke(c, 17.0, Stroke::new(1.0, MUTED));
    }
    p.circle_filled(c, 13.0, col);
    p.circle_stroke(c, 13.0, Stroke::new(1.0, Color32::from_black_alpha(60)));
    resp
}