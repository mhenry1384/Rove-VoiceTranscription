//! Pastes text into the focused app: put it on the clipboard, press Ctrl+V
//! (Cmd+V on macOS), then put the old clipboard text back.

use crate::hotkey;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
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

    let modifier = if cfg!(target_os = "macos") { Key::Meta } else { Key::Control };
    hotkey::set_injecting(true);
    let result = (|| -> Result<(), String> {
        let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
        enigo.key(modifier, Direction::Press).map_err(|e| e.to_string())?;
        let v = enigo.key(Key::Unicode('v'), Direction::Click);
        enigo.key(modifier, Direction::Release).map_err(|e| e.to_string())?;
        v.map_err(|e| e.to_string())
    })();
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
