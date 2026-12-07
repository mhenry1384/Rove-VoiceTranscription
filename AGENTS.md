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
