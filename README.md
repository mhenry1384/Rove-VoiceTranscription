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
Each works as press-to-toggle or hold-to-talk. A tap only counts when no other key is pressed
with it, so Right Alt still works normally in combinations.

## Setup

1. Get a free API key at <https://aistudio.google.com/apikey>.
2. Run the app; the settings window opens. Paste the key. The default model is
   `gemini-flash-latest`; "Load list" shows the others and checks the key.

The key is stored in plain text in the app's config folder
(`%APPDATA%\com.rove.voicetranscription\settings.json` on Windows).

## Platforms

- **Windows**: fully supported.
- **macOS**: needs Accessibility permission (for the shortcut, pasting and text box detection)
  and Microphone permission. Not yet tested.
- **Linux**: X11 only (the key listener doesn't work on Wayland). Text box detection isn't
  available, so text is always pasted right away.

## Development

```powershell
pnpm install
pnpm build          # release exe at src-tauri/target/release/rove-voicetranscription.exe
powershell -ExecutionPolicy Bypass -File scripts\register.ps1   # Start menu shortcut
```

Recordings are limited to 7 minutes (Gemini's 20 MB limit for inline audio).
