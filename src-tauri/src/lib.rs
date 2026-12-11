mod audio;
mod focus;
mod gemini;
mod hotkey;
mod overlay;
mod paste;
mod settings;

use settings::{HistoryItem, Settings, HISTORY_LEN};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent, Wry};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Longest recording we send in one request (Gemini accepts up to 20 MB inline).
const MAX_RECORDING: Duration = Duration::from_secs(7 * 60);
/// Shorter recordings are treated as an accidental key press.
const MIN_SECONDS: f32 = 0.35;

pub enum Cmd {
    Toggle,
    Start,
    Stop,
    Cancel,
    Transcribed(u64, Result<String, String>),
}

pub struct Shared {
    config_dir: PathBuf,
    settings: Mutex<Settings>,
    history: Mutex<Vec<HistoryItem>>,
    tx: Sender<Cmd>,
    combo_down: AtomicBool,
}

enum Phase {
    Idle,
    Recording(audio::Recorder, Instant),
    Transcribing(u64),
    Pending(String),
}

// ---------------------------------------------------------------------------
// Controller: one thread owns the recording state and reacts to commands.
// ---------------------------------------------------------------------------

fn set_phase(phase: &mut Phase, next: Phase) {
    hotkey::set_recording(matches!(next, Phase::Recording(..)));
    hotkey::set_busy(!matches!(next, Phase::Idle));
    *phase = next;
}

fn controller(app: AppHandle, shared: Arc<Shared>, rx: Receiver<Cmd>) {
    let probe = focus::Probe::new();
    let mut phase = Phase::Idle;
    let mut next_id: u64 = 0;

    loop {
        let wait = match phase {
            Phase::Recording(..) | Phase::Pending(_) => Duration::from_millis(150),
            _ => Duration::from_secs(1),
        };
        let cmd = match rx.recv_timeout(wait) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };

        let current = std::mem::replace(&mut phase, Phase::Idle);
        let next = match (cmd, current) {
            // Periodic checks.
            (None, Phase::Recording(rec, started)) if started.elapsed() >= MAX_RECORDING => {
                stop_recording(&app, &shared, rec, &mut next_id)
            }
            (None, Phase::Pending(text)) => {
                if probe.text_focused() == Some(true) {
                    deliver(&app, &shared, text)
                } else {
                    Phase::Pending(text)
                }
            }
            (None, other) => other,

            // Start.
            (Some(Cmd::Toggle | Cmd::Start), Phase::Idle | Phase::Pending(_)) => {
                start_recording(&app, &shared)
            }
            // Stop.
            (Some(Cmd::Toggle | Cmd::Stop), Phase::Recording(rec, _)) => {
                stop_recording(&app, &shared, rec, &mut next_id)
            }
            // Cancel.
            (Some(Cmd::Cancel), Phase::Recording(rec, _)) => {
                let _ = rec.stop();
                overlay::hide(&app);
                Phase::Idle
            }
            // Also dismisses an error or message shown while idle.
            (Some(Cmd::Cancel), Phase::Idle | Phase::Transcribing(_) | Phase::Pending(_)) => {
                overlay::hide(&app);
                Phase::Idle
            }
            // Transcription finished.
            (Some(Cmd::Transcribed(id, result)), Phase::Transcribing(current)) if id == current => {
                match result {
                    Ok(text) if text.is_empty() => {
                        overlay::flash(&app, "info", "No speech detected");
                        Phase::Idle
                    }
                    Ok(text) => {
                        add_history(&app, &shared, &text);
                        let always = shared.settings.lock().unwrap().paste_mode == "always";
                        if always || probe.text_focused() != Some(false) {
                            deliver(&app, &shared, text)
                        } else {
                            overlay::show(&app, "pending", &text);
                            Phase::Pending(text)
                        }
                    }
                    Err(e) => {
                        overlay::flash(&app, "error", &e);
                        Phase::Idle
                    }
                }
            }
            (Some(_), other) => other,
        };
        set_phase(&mut phase, next);
    }
}

fn start_recording(app: &AppHandle, shared: &Shared) -> Phase {
    let (has_key, microphone) = {
        let s = shared.settings.lock().unwrap();
        (!s.api_key.trim().is_empty(), s.microphone.clone())
    };
    if !has_key {
        overlay::flash(app, "error", "Add your Gemini API key in Settings first");
        show_settings(app);
        return Phase::Idle;
    }
    match audio::Recorder::start(app.clone(), microphone) {
        Ok(rec) => {
            gemini::warm_up();
            overlay::show(app, "recording", "");
            Phase::Recording(rec, Instant::now())
        }
        Err(e) => {
            overlay::flash(app, "error", &e);
            Phase::Idle
        }
    }
}

fn stop_recording(app: &AppHandle, shared: &Shared, rec: audio::Recorder, next_id: &mut u64) -> Phase {
    let captured = match rec.stop() {
        Ok(c) => c,
        Err(e) => {
            overlay::flash(app, "error", &e);
            return Phase::Idle;
        }
    };
    // Too short: an accidental key press, so just close.
    if captured.seconds() < MIN_SECONDS {
        overlay::hide(app);
        return Phase::Idle;
    }
    // Nothing said: don't send it, but say so and log why.
    let check = captured.speech_check();
    if !check.speech {
        gemini::log_line(&format!(
            "{} UTC  skipped: no speech detected  audio {:.1}s  speech {:.2}s  noise {:.4}  threshold {:.4}  loudest {:.4}",
            gemini::timestamp(), captured.seconds(), check.speech_seconds,
            check.noise, check.threshold, check.loudest,
        ));
        overlay::flash(app, "info", "No speech detected");
        return Phase::Idle;
    }

    *next_id += 1;
    let id = *next_id;
    let seconds = captured.seconds();
    let wav = audio::to_wav(&captured.samples, audio::TARGET_RATE);
    let (key, model, extra) = {
        let s = shared.settings.lock().unwrap();
        (s.api_key.clone(), s.model.clone(), s.extra_instructions.clone())
    };
    let tx = shared.tx.clone();
    std::thread::spawn(move || {
        let result = gemini::transcribe(&key, &model, &wav, seconds, &extra);
        let _ = tx.send(Cmd::Transcribed(id, result));
    });
    overlay::show(app, "transcribing", "");
    Phase::Transcribing(id)
}

fn deliver(app: &AppHandle, shared: &Shared, text: String) -> Phase {
    let restore = shared.settings.lock().unwrap().restore_clipboard;
    // Hide first so the overlay can never be the paste target.
    overlay::hide(app);
    match paste::paste(&text, restore) {
        Ok(()) => {}
        Err(e) => {
            overlay::flash(app, "error", &e);
        }
    }
    Phase::Idle
}

fn add_history(app: &AppHandle, shared: &Shared, text: &str) {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let items = {
        let mut h = shared.history.lock().unwrap();
        h.insert(0, HistoryItem { text: text.to_string(), time });
        h.truncate(HISTORY_LEN);
        settings::save_history(&shared.config_dir, &h);
        h.clone()
    };
    refresh_tray(app, &items);
    let _ = app.emit_to("main", "history-changed", ());
}

// ---------------------------------------------------------------------------
// Windows, tray and hotkeys.
// ---------------------------------------------------------------------------

fn show_settings(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn menu_label(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut label: String = one_line.chars().take(48).collect();
    if one_line.chars().count() > 48 {
        label.push('…');
    }
    label.replace('&', "&&")
}

fn build_menu(app: &AppHandle, history: &[HistoryItem]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if history.is_empty() {
        menu.append(&MenuItem::with_id(app, "none", "No transcriptions yet", false, None::<&str>)?)?;
    } else {
        menu.append(&MenuItem::with_id(app, "hint", "Click to copy:", false, None::<&str>)?)?;
        for (i, item) in history.iter().enumerate() {
            let id = format!("hist-{i}");
            menu.append(&MenuItem::with_id(app, id, menu_label(&item.text), true, None::<&str>)?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

fn refresh_tray(app: &AppHandle, history: &[HistoryItem]) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), build_menu(app, history)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn copy_history_item(app: &AppHandle, index: usize) -> Result<(), String> {
    let shared = app.state::<Arc<Shared>>();
    let text = shared
        .history
        .lock()
        .unwrap()
        .get(index)
        .map(|h| h.text.clone())
        .ok_or("That item is gone")?;
    paste::copy(&text)
}

fn apply_hotkey(app: &AppHandle, s: &Settings) -> Result<(), String> {
    let hold = s.hotkey_mode == "hold";
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    if s.hotkey == "combo" {
        hotkey::configure(None, hold);
        shortcuts
            .register(s.combo.trim())
            .map_err(|e| format!("Could not use \"{}\" as a shortcut: {e}", s.combo.trim()))
    } else {
        let trigger = hotkey::Trigger::from_id(&s.hotkey)
            .unwrap_or(hotkey::Trigger::Tap(hotkey::K::RAlt));
        hotkey::configure(Some(trigger), hold);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Commands for the settings window and the overlay.
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_settings(shared: State<Arc<Shared>>) -> Settings {
    shared.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(app: AppHandle, shared: State<Arc<Shared>>, settings: Settings) -> Result<(), String> {
    settings::save_settings(&shared.config_dir, &settings)?;
    *shared.settings.lock().unwrap() = settings.clone();
    apply_hotkey(&app, &settings)
}

#[tauri::command]
fn get_history(shared: State<Arc<Shared>>) -> Vec<HistoryItem> {
    shared.history.lock().unwrap().clone()
}

#[tauri::command]
fn copy_history(app: AppHandle, index: usize) -> Result<(), String> {
    copy_history_item(&app, index)
}

#[tauri::command]
fn clear_history(app: AppHandle, shared: State<Arc<Shared>>) {
    shared.history.lock().unwrap().clear();
    settings::save_history(&shared.config_dir, &[]);
    refresh_tray(&app, &[]);
}

#[tauri::command]
async fn list_microphones() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(audio::list_microphones)
        .await
        .unwrap_or_default()
}

#[tauri::command]
async fn list_models(api_key: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || gemini::list_models(&api_key))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn overlay_stop(shared: State<Arc<Shared>>) {
    let _ = shared.tx.send(Cmd::Stop);
}

#[tauri::command]
fn overlay_cancel(shared: State<Arc<Shared>>) {
    let _ = shared.tx.send(Cmd::Cancel);
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Only https links can be opened".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    }
    .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_settings(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    let shared = app.state::<Arc<Shared>>();
                    let hold = shared.settings.lock().unwrap().hotkey_mode == "hold";
                    match event.state() {
                        ShortcutState::Pressed => {
                            // Ignore key repeat while the combination is held.
                            if !shared.combo_down.swap(true, Ordering::SeqCst) {
                                let _ = shared.tx.send(if hold { Cmd::Start } else { Cmd::Toggle });
                            }
                        }
                        ShortcutState::Released => {
                            shared.combo_down.store(false, Ordering::SeqCst);
                            if hold {
                                let _ = shared.tx.send(Cmd::Stop);
                            }
                        }
                    }
                })
                .build(),
        )
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                focus::request_access();
            }

            let handle = app.handle().clone();
            let config_dir = app.path().app_config_dir()?;
            gemini::init(config_dir.clone());
            let settings = settings::load_settings(&config_dir);
            let history = settings::load_history(&config_dir);
            let (tx, rx) = channel();
            let shared = Arc::new(Shared {
                config_dir,
                settings: Mutex::new(settings.clone()),
                history: Mutex::new(history.clone()),
                tx: tx.clone(),
                combo_down: AtomicBool::new(false),
            });
            app.manage(shared.clone());

            hotkey::start(tx);
            if let Err(e) = apply_hotkey(&handle, &settings) {
                eprintln!("{e}");
            }
            overlay::prepare(&handle);

            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("app icon"))
                .tooltip("Rove VoiceTranscription")
                .menu(&build_menu(&handle, &history)?)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "settings" => show_settings(app),
                    "quit" => app.exit(0),
                    id => {
                        if let Some(i) = id.strip_prefix("hist-").and_then(|n| n.parse().ok()) {
                            if let Err(e) = copy_history_item(app, i) {
                                overlay::flash(app, "error", &e);
                            }
                        }
                    }
                })
                .build(app)?;

            std::thread::spawn(move || controller(handle, shared, rx));

            if settings.api_key.trim().is_empty() {
                show_settings(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_history,
            copy_history,
            clear_history,
            list_microphones,
            list_models,
            overlay_stop,
            overlay_cancel,
            open_url,
            get_autostart,
            set_autostart
        ])
        .run(tauri::generate_context!())
        .expect("error while running Rove VoiceTranscription");
}
