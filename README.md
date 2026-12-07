# Rove VoiceTranscription

Press a key, talk, and what you said is typed into the text box you're working in.

- Press your shortcut (Right Alt by default). A small overlay appears at the bottom of the
  screen with live microphone levels.
- Press it again to stop (or hold it while talking, in push-to-talk mode). Esc cancels.
- The recording is transcribed by Google Gemini and pasted into the focused text box.
- If no text box has focus, the text waits, and is pasted as soon as you click in one
  (Esc discards it). You can also choose to always paste right away.
- The last five transcriptions are kept in the tray menu and the settings window, ready to copy.

## Shortcut options

Right Alt, Right Ctrl, Right Shift, double-tap Left Ctrl, double-tap Right Ctrl, double-tap
Left Shift, double-tap Left Alt, or any key combination (e.g. `CommandOrControl+Shift+Space`).
On macOS, Alt is Option, and Right Command replaces Right Ctrl (Macs have no Right Control key).
Each works as press-to-toggle or hold-to-talk. A tap only counts when no other key is pressed
with it, so Right Alt still works normally in combinations.

## Setup

1. Get a free API key at <https://aistudio.google.com/apikey>.
2. Run the app; the settings window opens. Paste the key. The default model is
   `gemini-flash-latest`; "Load list" shows the others and checks the key.

The key is stored in plain text in the app's config folder, never in this repository:
`%APPDATA%\com.rove.voicetranscription\settings.json` on Windows,
`~/Library/Application Support/com.rove.voicetranscription/settings.json` on macOS.

## Platforms

- **Windows**: fully supported.
- **macOS**: on first launch macOS asks for Accessibility permission (System Settings >
  Privacy & Security > Accessibility). Turn it on for Rove VoiceTranscription: the shortcut,
  pasting and text box detection all need it. The microphone permission is asked for on the
  first recording. A locally built app is only ad-hoc signed, so after a rebuild macOS may
  treat it as a new app: if the shortcut stops working, remove the app from the Accessibility
  list and add it again.
- **Linux**: X11 only (the key listener doesn't work on Wayland). Text box detection isn't
  available, so text is always pasted right away.

## Development

Windows:

```powershell
pnpm install
pnpm build          # release exe at src-tauri/target/release/rove-voicetranscription.exe
powershell -ExecutionPolicy Bypass -File scripts\register.ps1   # Start menu shortcut
```

macOS:

```sh
pnpm install
pnpm tauri build --bundles app
open "src-tauri/target/release/bundle/macos/Rove VoiceTranscription.app"
```

The app lives in the menu bar (no Dock icon). Run it from the `.app` bundle, not the bare
binary, so macOS shows the microphone prompt and lists the app under Accessibility.

Recordings are limited to 7 minutes (Gemini's 20 MB limit for inline audio).
