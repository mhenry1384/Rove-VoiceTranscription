//! Pastes text into the focused app: put it on the clipboard, press Ctrl+V
//! (Cmd+V on macOS), then put the old clipboard text back.

use crate::hotkey;
use std::thread::sleep;
use std::time::Duration;

pub fn copy(text: &str) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text.to_string()))
        .map_err(|e| format!("Could not use the clipboard: {e}"))
}

pub fn paste(text: &str, restore_clipboard: bool) -> Result<(), String> {
    hotkey::wait_modifiers_released(Duration::from_millis(1500));

    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Could not use the clipboard: {e}"))?;
    let previous = if restore_clipboard {
        clipboard.get_text().ok()
    } else {
        None
    };
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("Could not use the clipboard: {e}"))?;
    sleep(Duration::from_millis(40));

    hotkey::set_injecting(true);
    let result = press_paste();
    sleep(Duration::from_millis(60));
    hotkey::set_injecting(false);
    result.map_err(|e| format!("Could not paste: {e}"))?;

    if let Some(previous) = previous {
        std::thread::spawn(move || {
            // Give the target app time to read the clipboard first.
            sleep(Duration::from_millis(600));
            if let Ok(mut c) = arboard::Clipboard::new() {
                let _ = c.set_text(previous);
            }
        });
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn press_paste() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
    enigo.key(Key::Control, Direction::Press).map_err(|e| e.to_string())?;
    let v = enigo.key(Key::Unicode('v'), Direction::Click);
    enigo.key(Key::Control, Direction::Release).map_err(|e| e.to_string())?;
    v.map_err(|e| e.to_string())
}

/// macOS: post Cmd+V straight to the event system. (enigo looks up the keyboard
/// layout, which macOS only allows on the main thread.) Key code 9 is V, the same
/// key every Mac app uses for paste.
#[cfg(target_os = "macos")]
fn press_paste() -> Result<(), String> {
    use std::ffi::c_void;
    type Ref = *mut c_void;
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
        fn CGEventSetFlags(event: Ref, flags: u64);
        fn CGEventPost(tap: u32, event: Ref);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: Ref);
    }
    const KEY_V: u16 = 9;
    const COMMAND: u64 = 0x100000;
    const HID_TAP: u32 = 0;
    unsafe {
        for down in [true, false] {
            let event = CGEventCreateKeyboardEvent(std::ptr::null_mut(), KEY_V, down);
            if event.is_null() {
                return Err("macOS refused the key press (check the Accessibility permission)".into());
            }
            CGEventSetFlags(event, COMMAND);
            CGEventPost(HID_TAP, event);
            CFRelease(event);
        }
    }
    Ok(())
}
