//! The floating pill near the bottom of the screen. It must never take focus
//! away from the app the user is typing into.

use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

const WIDTH: f64 = 380.0;
const HEIGHT: f64 = 64.0;
const BOTTOM_MARGIN: f64 = 96.0;

/// Bumped on every show/hide so a delayed auto-hide doesn't hide a newer state.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("overlay")
}

/// Makes the overlay a no-activate tool window (Windows) so clicks on it don't steal focus.
pub fn prepare(app: &AppHandle) {
    #[cfg(windows)]
    if let Some(w) = window(app) {
        if let Ok(hwnd) = w.hwnd() {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::*;
            let hwnd = HWND(hwnd.0 as _);
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let add = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | add);
            }
        }
    }
    // macOS: never become the key window (so focus stays in the app being typed
    // into), and show on every Space, including over full-screen apps.
    #[cfg(target_os = "macos")]
    if let Some(w) = window(app) {
        let _ = w.set_focusable(false);
        let _ = w.set_visible_on_all_workspaces(true);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = app;
}

fn position(app: &AppHandle, w: &WebviewWindow) {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let scale = m.scale_factor();
    let (mw, mh) = (m.size().width as f64, m.size().height as f64);
    let (w_px, h_px) = (WIDTH * scale, HEIGHT * scale);
    let x = m.position().x as f64 + (mw - w_px) / 2.0;
    let y = m.position().y as f64 + mh - h_px - BOTTOM_MARGIN * scale;
    let _ = w.set_size(tauri::PhysicalSize::new(w_px.round() as u32, h_px.round() as u32));
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

fn show_window(app: &AppHandle) {
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(w) = window(&app2) else { return };
        #[cfg(windows)]
        let visible = w.hwnd().is_ok_and(|h| unsafe {
            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(
                windows::Win32::Foundation::HWND(h.0 as _),
            )
            .as_bool()
        });
        #[cfg(not(windows))]
        let visible = w.is_visible().unwrap_or(false);
        if !visible {
            position(&app2, &w);
        }
        #[cfg(windows)]
        {
            if let Ok(hwnd) = w.hwnd() {
                use windows::Win32::Foundation::HWND;
                use windows::Win32::UI::WindowsAndMessaging::*;
                let hwnd = HWND(hwnd.0 as _);
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                return;
            }
        }
        if !visible {
            let _ = w.show();
        }
    });
}

/// Shows the overlay in a lasting state: "recording", "transcribing" or "pending".
pub fn show(app: &AppHandle, state: &str, text: &str) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let _ = app.emit_to("overlay", "overlay", json!({ "state": state, "text": text }));
    show_window(app);
}

/// Shows a short message ("done", "info" or "error") and hides it again after a moment.
pub fn flash(app: &AppHandle, state: &str, text: &str) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = app.emit_to("overlay", "overlay", json!({ "state": state, "text": text }));
    show_window(app);
    let ms = match state {
        "done" => 900,
        "error" => 5000,
        _ => 1800,
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        if GENERATION.load(Ordering::SeqCst) == generation {
            hide(&app);
        }
    });
}

pub fn hide(app: &AppHandle) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(w) = window(&app2) else { return };
        // On Windows the overlay is shown with ShowWindow, so Tauri still thinks it is
        // hidden and w.hide() would do nothing. Hide it the same way it was shown.
        #[cfg(windows)]
        if let Ok(hwnd) = w.hwnd() {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::*;
            unsafe {
                let _ = ShowWindow(HWND(hwnd.0 as _), SW_HIDE);
            }
            return;
        }
        let _ = w.hide();
    });
}
