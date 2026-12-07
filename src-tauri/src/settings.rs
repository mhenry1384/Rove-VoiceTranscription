use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const HISTORY_LEN: usize = 5;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub api_key: String,
    pub model: String,
    /// One of the trigger ids in `hotkey::Trigger::from_id`, or "combo".
    pub hotkey: String,
    /// "toggle" (press to start, press again to stop) or "hold" (push to talk).
    pub hotkey_mode: String,
    /// Key combination used when `hotkey` is "combo", e.g. "CommandOrControl+Shift+Space".
    pub combo: String,
    /// "smart": wait until a text box has focus. "always": paste right away.
    pub paste_mode: String,
    pub restore_clipboard: bool,
    pub extra_instructions: String,
    /// Input device name; empty means the system default.
    pub microphone: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: "gemini-3.1-flash-lite".into(),
            hotkey: "right_alt".into(),
            hotkey_mode: "toggle".into(),
            combo: "CommandOrControl+Shift+Space".into(),
            paste_mode: "smart".into(),
            restore_clipboard: true,
            extra_instructions: String::new(),
            microphone: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HistoryItem {
    pub text: String,
    /// Seconds since the Unix epoch.
    pub time: u64,
}

fn settings_path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn history_path(dir: &Path) -> PathBuf {
    dir.join("history.json")
}

pub fn load_settings(dir: &Path) -> Settings {
    fs::read_to_string(settings_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(settings_path(dir), json).map_err(|e| e.to_string())
}

pub fn load_history(dir: &Path) -> Vec<HistoryItem> {
    let mut items: Vec<HistoryItem> = fs::read_to_string(history_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    items.truncate(HISTORY_LEN);
    items
}

pub fn save_history(dir: &Path, items: &[HistoryItem]) {
    let _ = fs::create_dir_all(dir);
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = fs::write(history_path(dir), json);
    }
}
