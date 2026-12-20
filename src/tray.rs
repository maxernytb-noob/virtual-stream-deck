//! Running in the background: a tray icon, and hiding/showing the window natively.
//! Native ShowWindow because eframe does not run frames for a hidden window,
//! so a viewport command sent while hidden would never be processed.

use std::sync::atomic::{AtomicIsize, Ordering};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

static HWND: AtomicIsize = AtomicIsize::new(0);

#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
}

pub fn remember(frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if HWND.load(Ordering::Relaxed) != 0 {
        return;
    }
    if let Ok(h) = frame.window_handle() {
        if let RawWindowHandle::Win32(w) = h.as_raw() {
            HWND.store(w.hwnd.get(), Ordering::Relaxed);
        }
    }
}

pub fn show() {
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        // SAFETY: plain Win32 calls on our own top-level window handle.
        unsafe {
            ShowWindow(h, 9); // SW_RESTORE: also un-minimises
            SetForegroundWindow(h);
        }
    }
}

pub fn hide() {
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        // SAFETY: as above.
        unsafe {
            ShowWindow(h, 0); // SW_HIDE
        }
    }
}

/// 32x32 icon: a dark machined key with the lit amber index, same as the title-bar mark.
pub fn icon_rgba() -> (Vec<u8>, u32) {
    let n = 32u32;
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Rounded square, radius 7, 1 px inset.
            let (cx, cy) = (fx.clamp(8.0, 24.0), fy.clamp(8.0, 24.0));
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let a = (7.5 - d).clamp(0.0, 1.0);
            let t = fy / n as f32;
            let metal = (92.0 - 50.0 * t) as u8;
            let lit = (17..=27).contains(&x) && (22..=24).contains(&y);
            let (r, g, b) = if lit { (240, 189, 130) } else { (metal, metal + 4, metal + 12) };
            px.extend_from_slice(&[r, g, b, (a * 255.0) as u8]);
        }
    }
    (px, n)
}

/// Builds the tray icon. Must run on the main (event loop) thread; keep the result alive.
pub fn build(open: &str, quit: &str, on_quit: impl Fn() + Send + Sync + 'static) -> Option<TrayIcon> {
    let menu = Menu::new();
    let open_item = MenuItem::new(open, true, None);
    let quit_item = MenuItem::new(quit, true, None);
    menu.append(&open_item).ok()?;
    menu.append(&quit_item).ok()?;
    let (open_id, quit_id) = (open_item.id().clone(), quit_item.id().clone());
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id {
            show();
        } else if e.id == quit_id {
            on_quit();
        }
    }));
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            show();
        }
    }));
    let (rgba, n) = icon_rgba();
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Virtual Stream Deck")
        .with_icon(tray_icon::Icon::from_rgba(rgba, n, n).ok()?)
        .build()
        .ok()
}
