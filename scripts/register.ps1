# Adds a Start menu shortcut for the release build, for the current user only.
# Run after `pnpm build`. Pass -Unregister to undo.
param([switch]$Unregister)

$ErrorActionPreference = "Stop"
$exe = (Resolve-Path "$PSScriptRoot\..\src-tauri\target\release\rove-voicetranscription.exe" -ErrorAction SilentlyContinue).Path
$shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Rove VoiceTranscription.lnk"

if ($Unregister) {
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    Write-Output "Removed the Start menu shortcut."
    return
}

if (-not $exe) { throw "Release build not found. Run 'pnpm build' first." }

$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($shortcut)
$link.TargetPath = $exe
$link.WorkingDirectory = Split-Path $exe
$link.IconLocation = "$exe,0"
$link.Description = "Rove VoiceTranscription"
$link.Save()
Write-Output "Added Start menu shortcut: $shortcut"
