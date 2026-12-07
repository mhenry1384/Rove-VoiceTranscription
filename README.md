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
   `gemini-3.1-flash-lite`, the fastest in testing; the ▾ button next to it lists every model
   the key can use (and checks the key).

The key is stored in plain text in the app's config folder, never in this repository:
`%APPDATA%\com.rove.voicetranscription\settings.json` on Windows,
`~/Library/Application Support/com.rove.voicetranscription/settings.json` on macOS.

Each transcription adds a line to `transcriptions.log` in the same folder: the model, the
audio length, the total time, and every request made to Gemini with its status and time
(for example `Budget 503 2104ms, Budget 200 812ms` is one busy reply and a retry). Use it
to see where the time goes when a transcription is slow.

## Platforms

- **Windows**: fully supported.
- **macOS**: the app needs two permissions, both under System Settings > Privacy & Security:
  **Accessibility** (pasting, text box detection) and **Input Monitoring** (the shortcut;
  without it the app never sees key presses). macOS asks for both on first launch; the
  microphone permission is asked for on the first recording. **Quit and reopen the app after
  granting them.** A copy that started before they were granted keeps running without key
  presses, so the shortcut does nothing even though both switches show as on.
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
scripts/mac-signing-cert.sh     # once per Mac: self-signed signing certificate
pnpm install
pnpm tauri build --bundles app
ln -sfn "$PWD/src-tauri/target/release/bundle/macos/Rove VoiceTranscription.app" \
        "/Applications/Rove VoiceTranscription.app"     # once: link it into Applications
open "/Applications/Rove VoiceTranscription.app"
```

The app lives in the menu bar (no Dock icon). Run it from the `.app` bundle, not the bare
binary, so macOS shows the microphone prompt and lists the app under Accessibility.

Builds are signed with the "Rove Local Code Signing" certificate from
`scripts/mac-signing-cert.sh` (the build fails without it). Because every build has the
same signer, macOS keeps the permissions across rebuilds. Switching signers (for example
the first signed build after ad-hoc ones) makes macOS treat it as a new app: grant both
permissions again, then reopen the app.

If the shortcut stops working and the app isn't listed under Accessibility or Input
Monitoring (e.g. on a managed Mac with no + button), reset its permissions so macOS asks
again, allow both prompts, then quit and reopen the app:

```sh
tccutil reset Accessibility com.rove.voicetranscription
tccutil reset ListenEvent com.rove.voicetranscription
open "/Applications/Rove VoiceTranscription.app"
```

Recordings are limited to 7 minutes (Gemini's 20 MB limit for inline audio).
