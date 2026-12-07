//! Global keyboard listener that recognizes modifier-only gestures such as
//! "tap Right Alt" or "double-tap Left Ctrl". Plain key combinations go
//! through tauri-plugin-global-shortcut instead (see lib.rs).
//!
//! Windows uses a low-level keyboard hook (WH_KEYBOARD_LL) and macOS a
//! listen-only Quartz event tap; both can tell our own injected Ctrl/Cmd+V apart
//! from real key presses. Linux (X11) uses rdev.

use crate::Cmd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum K {
    LAlt,
    RAlt,
    LCtrl,
    RCtrl,
    LShift,
    RShift,
    LMeta,
    RMeta,
    Esc,
    Other,
}

impl K {
    fn modifier_bit(self) -> u32 {
        match self {
            K::LAlt => 1,
            K::RAlt => 2,
            K::LCtrl => 4,
            K::RCtrl => 8,
            K::LShift => 16,
            K::RShift => 32,
            K::LMeta => 64,
            K::RMeta => 128,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    Tap(K),
    DoubleTap(K),
}

impl Trigger {
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "right_alt" => Trigger::Tap(K::RAlt),
            "right_ctrl" => Trigger::Tap(K::RCtrl),
            "right_shift" => Trigger::Tap(K::RShift),
            "double_left_ctrl" => Trigger::DoubleTap(K::LCtrl),
            "double_right_ctrl" => Trigger::DoubleTap(K::RCtrl),
            "double_left_shift" => Trigger::DoubleTap(K::LShift),
            "double_left_alt" => Trigger::DoubleTap(K::LAlt),
            "right_cmd" => Trigger::Tap(K::RMeta),
            "double_right_cmd" => Trigger::DoubleTap(K::RMeta),
            _ => return None,
        })
    }

    fn key(self) -> K {
        match self {
            Trigger::Tap(k) | Trigger::DoubleTap(k) => k,
        }
    }
}

#[derive(Clone, Copy)]
struct Config {
    trigger: Trigger,
    hold: bool,
}

#[derive(Default)]
struct Gesture {
    down_at: Option<Instant>,
    other: bool,
    is_second: bool,
    holding: bool,
    last_tap: Option<Instant>,
}

/// A press-and-release shorter than this, with no other key in between, is a tap.
const TAP_MAX: Duration = Duration::from_millis(500);
/// The second tap of a double tap must start within this time of the first one ending.
const DOUBLE_GAP: Duration = Duration::from_millis(400);

static TX: OnceLock<Sender<Cmd>> = OnceLock::new();
static CONFIG: RwLock<Option<Config>> = RwLock::new(None);
static STATE: Mutex<Gesture> = Mutex::new(Gesture {
    down_at: None,
    other: false,
    is_second: false,
    holding: false,
    last_tap: None,
});
/// Set while a recording is running: then a single tap stops it, even for double-tap triggers.
static RECORDING: AtomicBool = AtomicBool::new(false);
/// Set while anything is in progress (recording, transcribing, waiting to paste): Esc cancels.
static BUSY: AtomicBool = AtomicBool::new(false);
/// Modifiers currently held (bit per key), tracked from real key events.
static MODS: AtomicU32 = AtomicU32::new(0);
/// Set while we inject keystrokes ourselves (non-Windows; Windows uses the injected flag).
static INJECTING: AtomicBool = AtomicBool::new(false);

pub fn set_recording(v: bool) {
    RECORDING.store(v, Ordering::SeqCst);
}

pub fn set_busy(v: bool) {
    BUSY.store(v, Ordering::SeqCst);
}

pub fn set_injecting(v: bool) {
    INJECTING.store(v, Ordering::SeqCst);
}

/// Sets the modifier-key trigger. `None` turns it off (e.g. when a key combination is used).
pub fn configure(trigger: Option<Trigger>, hold: bool) {
    *CONFIG.write().unwrap() = trigger.map(|trigger| Config { trigger, hold });
    *STATE.lock().unwrap() = Gesture::default();
}

fn send(cmd: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(cmd);
    }
}

/// Waits until no modifier keys are held, so a paste is not turned into Ctrl+Alt+V.
pub fn wait_modifiers_released(timeout: Duration) {
    let start = Instant::now();
    while modifiers_down() && start.elapsed() < timeout {
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
fn modifiers_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
    keys.iter()
        .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } as u16 & 0x8000 != 0)
}

#[cfg(target_os = "macos")]
fn modifiers_down() -> bool {
    // Shift, Control, Option, Command.
    const MASK: u64 = 0x20000 | 0x40000 | 0x80000 | 0x100000;
    unsafe { mac::CGEventSourceFlagsState(mac::COMBINED_SESSION_STATE) & MASK != 0 }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn modifiers_down() -> bool {
    MODS.load(Ordering::SeqCst) != 0
}

fn handle(k: K, down: bool) {
    let bit = k.modifier_bit();
    if bit != 0 {
        if down {
            MODS.fetch_or(bit, Ordering::SeqCst);
        } else {
            MODS.fetch_and(!bit, Ordering::SeqCst);
        }
    }

    if k == K::Esc && down && BUSY.load(Ordering::SeqCst) {
        send(Cmd::Cancel);
    }

    let Some(cfg) = *CONFIG.read().unwrap() else {
        return;
    };
    let double = matches!(cfg.trigger, Trigger::DoubleTap(_));
    let target = cfg.trigger.key();
    let now = Instant::now();
    let mut g = STATE.lock().unwrap();

    if k != target {
        if down {
            if g.down_at.is_some() {
                g.other = true;
                if g.holding {
                    g.holding = false;
                    send(Cmd::Cancel);
                }
            }
            g.last_tap = None;
        }
        return;
    }

    if down {
        if g.down_at.is_some() {
            return; // auto-repeat
        }
        g.down_at = Some(now);
        g.other = false;
        g.is_second = double && g.last_tap.is_some_and(|t| now - t < DOUBLE_GAP);
        if matches!(target, K::LAlt | K::RAlt) {
            suppress_alt_menu();
        }
        if cfg.hold && (!double || g.is_second) {
            g.holding = true;
            send(Cmd::Start);
        }
        return;
    }

    let Some(pressed) = g.down_at.take() else {
        return;
    };
    let clean = !g.other && now - pressed < TAP_MAX;

    if cfg.hold {
        if g.holding {
            g.holding = false;
            send(Cmd::Stop);
        }
        g.last_tap = if double && !g.is_second && clean { Some(now) } else { None };
        return;
    }

    if !clean {
        g.last_tap = None;
        return;
    }
    if !double || g.is_second || RECORDING.load(Ordering::SeqCst) {
        g.last_tap = None;
        send(Cmd::Toggle);
    } else {
        g.last_tap = Some(now);
    }
}

/// Releasing Alt on its own opens the menu bar in many Windows apps, which would
/// steal focus from the text box. Pressing an unassigned key while Alt is down
/// stops that (the same trick PowerToys uses).
#[cfg(windows)]
fn suppress_alt_menu() {
    std::thread::spawn(|| unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    });
}

#[cfg(not(windows))]
fn suppress_alt_menu() {}

pub fn start(tx: Sender<Cmd>) {
    let _ = TX.set(tx);
    std::thread::spawn(listen);
}

#[cfg(windows)]
fn listen() {
    use windows::Win32::Foundation::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let injected = kb.flags.0 & LLKHF_INJECTED.0 != 0;
            if !injected {
                let msg = wparam.0 as u32;
                let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                let k = match kb.vkCode {
                    0xA4 => K::LAlt,
                    0xA5 => K::RAlt,
                    0xA2 => K::LCtrl,
                    0xA3 => K::RCtrl,
                    0xA0 => K::LShift,
                    0xA1 => K::RShift,
                    0x5B => K::LMeta,
                    0x5C => K::RMeta,
                    0x1B => K::Esc,
                    _ => K::Other,
                };
                handle(k, down);
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), HINSTANCE(module.0), 0).is_err() {
            eprintln!("Could not install the keyboard hook");
            return;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;

    pub type CFTypeRef = *const c_void;
    pub type CGEventRef = *mut c_void;
    pub type Callback =
        extern "C" fn(proxy: *mut c_void, kind: u32, event: CGEventRef, user: *mut c_void) -> CGEventRef;

    pub const COMBINED_SESSION_STATE: i32 = 0;
    pub const SESSION_TAP: u32 = 1;
    pub const HEAD_INSERT: u32 = 0;
    pub const LISTEN_ONLY: u32 = 1;
    pub const KEY_DOWN: u32 = 10;
    pub const KEY_UP: u32 = 11;
    pub const FLAGS_CHANGED: u32 = 12;
    pub const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    pub const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
    pub const FIELD_KEYCODE: u32 = 9;
    pub const FIELD_SOURCE_PID: u32 = 41;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events: u64,
            callback: Callback,
            user: *mut c_void,
        ) -> CFTypeRef;
        pub fn CGEventTapEnable(tap: CFTypeRef, enable: bool);
        pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        pub fn CGEventGetFlags(event: CGEventRef) -> u64;
        pub fn CGEventSourceFlagsState(state: i32) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub static kCFRunLoopCommonModes: CFTypeRef;
        pub fn CFMachPortCreateRunLoopSource(alloc: CFTypeRef, port: CFTypeRef, order: isize) -> CFTypeRef;
        pub fn CFRunLoopGetCurrent() -> CFTypeRef;
        pub fn CFRunLoopAddSource(rl: CFTypeRef, source: CFTypeRef, mode: CFTypeRef);
        pub fn CFRunLoopRun();
    }
}

/// macOS: a listen-only event tap on its own run loop thread. It needs the
/// Accessibility (or Input Monitoring) permission; until that is granted the tap
/// can't be created, so keep trying.
#[cfg(target_os = "macos")]
fn listen() {
    use mac::*;
    use std::ffi::c_void;
    use std::sync::atomic::AtomicPtr;

    static TAP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    extern "C" fn callback(_proxy: *mut c_void, kind: u32, event: CGEventRef, _user: *mut c_void) -> CGEventRef {
        unsafe {
            if kind == TAP_DISABLED_BY_TIMEOUT || kind == TAP_DISABLED_BY_USER_INPUT {
                let tap = TAP.load(Ordering::SeqCst);
                if !tap.is_null() {
                    CGEventTapEnable(tap, true);
                }
                return event;
            }
            let own = CGEventGetIntegerValueField(event, FIELD_SOURCE_PID) == std::process::id() as i64;
            if own || INJECTING.load(Ordering::SeqCst) {
                return event;
            }
            let code = CGEventGetIntegerValueField(event, FIELD_KEYCODE);
            match kind {
                KEY_DOWN | KEY_UP => {
                    let k = if code == 53 { K::Esc } else { K::Other };
                    handle(k, kind == KEY_DOWN);
                }
                FLAGS_CHANGED => {
                    // Device-dependent flag bit for each left/right modifier key.
                    let (k, bit) = match code {
                        58 => (K::LAlt, 0x20),
                        61 => (K::RAlt, 0x40),
                        59 => (K::LCtrl, 0x1),
                        62 => (K::RCtrl, 0x2000),
                        56 => (K::LShift, 0x2),
                        60 => (K::RShift, 0x4),
                        55 => (K::LMeta, 0x8),
                        54 => (K::RMeta, 0x10),
                        _ => return event,
                    };
                    handle(k, CGEventGetFlags(event) & bit != 0);
                }
                _ => {}
            }
        }
        event
    }

    let mask = (1u64 << KEY_DOWN) | (1u64 << KEY_UP) | (1u64 << FLAGS_CHANGED);
    unsafe {
        let tap = loop {
            let tap = CGEventTapCreate(SESSION_TAP, HEAD_INSERT, LISTEN_ONLY, mask, callback, std::ptr::null_mut());
            if !tap.is_null() {
                break tap;
            }
            std::thread::sleep(Duration::from_secs(2));
        };
        TAP.store(tap as *mut c_void, Ordering::SeqCst);
        let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        CFRunLoopRun();
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn listen() {
    use rdev::{EventType, Key};
    let map = |key: Key| match key {
        Key::Alt => K::LAlt,
        Key::AltGr => K::RAlt,
        Key::ControlLeft => K::LCtrl,
        Key::ControlRight => K::RCtrl,
        Key::ShiftLeft => K::LShift,
        Key::ShiftRight => K::RShift,
        Key::MetaLeft => K::LMeta,
        Key::MetaRight => K::RMeta,
        Key::Escape => K::Esc,
        _ => K::Other,
    };
    let result = rdev::listen(move |event| {
        if INJECTING.load(Ordering::SeqCst) {
            return;
        }
        match event.event_type {
            EventType::KeyPress(key) => handle(map(key), true),
            EventType::KeyRelease(key) => handle(map(key), false),
            _ => {}
        }
    });
    if let Err(e) = result {
        eprintln!("Keyboard listener failed: {e:?}");
    }
}
