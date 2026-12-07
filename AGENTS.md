# Rove VoiceTranscription

Read and follow the shared rules in [../../dotfiles/AGENTS.md](../../dotfiles/AGENTS.md) first (git, release builds, version bumps, installers, debug builds). This file only has what is specific to this project.

Rove VoiceTranscription is a tray app built with Tauri 2: press a shortcut, talk, and the
speech is transcribed by Google Gemini and pasted into the focused text box. The frontend is
plain HTML, CSS and JavaScript in `src/` (`index.html` is the settings window, `overlay.html`
the recording pill). The Rust backend is in `src-tauri/src/`:

- `lib.rs`: app setup, tray, commands, and the controller thread that owns the
  recording / transcribing / waiting-to-paste state.
- `hotkey.rs`: modifier-only shortcuts (tap Right Alt, double-tap Left Ctrl, ...). A
  `WH_KEYBOARD_LL` hook on Windows, rdev on macOS and Linux. Key combinations use
  tauri-plugin-global-shortcut instead.
- `audio.rs`: microphone capture (cpal), resampled to 16 kHz mono WAV.
- `gemini.rs`: Gemini `generateContent` and model list calls.
- `focus.rs`: is the focused element a text box? UI Automation on Windows, the
  Accessibility API on macOS, unknown (always paste) on Linux.
- `paste.rs`: clipboard + Ctrl/Cmd+V, then restores the previous clipboard text.
- `overlay.rs`: shows the overlay without taking focus (`WS_EX_NOACTIVATE` on Windows).

## Release builds

- Build with `pnpm build`.
- The exe is `rove-voicetranscription.exe`; close it with
  `Stop-Process -Name rove-voicetranscription -Force -ErrorAction SilentlyContinue` if it
  blocks the build.
- `scripts/register.ps1` adds a Start menu shortcut for the release exe.

## macOS

- Build with `pnpm tauri build --bundles app`. Builds are signed with the self-signed
  "Rove Local Code Signing" certificate (`bundle.macOS.signingIdentity` in
  `tauri.conf.json`); run `scripts/mac-signing-cert.sh` once if the build says the identity
  is missing. Keep `hardenedRuntime` false: with it on, the microphone needs an entitlement.
- `/Applications/Rove VoiceTranscription.app` is a symlink to the bundle in
  `src-tauri/target/release/bundle/macos/`, so a rebuild updates it. Quit the app with
  `osascript -e 'quit app "Rove VoiceTranscription"'` and reopen it with
  `open "/Applications/Rove VoiceTranscription.app"`.
- The shortcut needs Accessibility and Input Monitoring (TCC services `Accessibility` and
  `ListenEvent`). The event tap only gets key presses if both were granted before the app
  started, so after the user grants them, restart the app. When the user says the shortcut
  does nothing, a restart is the first thing to try.
- Don't guess about permissions: read macOS's log. `log` is a zsh builtin, so call
  `/usr/bin/log`:
  ```sh
  /usr/bin/log show --last 30m --predicate 'process == "tccd"' --style compact > tcc.log
  ```
  Match `AUTHREQ_SUBJECT` lines for `com.rove.voicetranscription` to the `AUTHREQ_CTX`
  (service) and `AUTHREQ_RESULT` lines with the same `msgID`. `authValue` 0 = denied,
  1 = not decided yet, 2 = allowed. The TCC databases themselves can't be read.
- Only reset permissions (`tccutil reset Accessibility|ListenEvent
  com.rove.voicetranscription`) when the app has lost them and the user can't re-add it in
  System Settings. A reset always means granting both again and restarting the app.
