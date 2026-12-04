#!/usr/bin/env bash
# Removes the app, CLI, and SentFinder LaunchAgents; preserves workspace data.
set -euo pipefail

main() {
  [[ $(uname -s) == Darwin ]] || { printf '%s\n' 'This uninstaller is for macOS.' >&2; return 1; }
  local agents="$HOME/Library/LaunchAgents" domain label plist app profile temp
  domain="gui/$(id -u)"
  for label in serve autopilot-hermes autopilot-claude autopilot-codex; do
    plist="$agents/ai.sentfinder.$label.plist"
    if launchctl print "$domain/ai.sentfinder.$label" >/dev/null 2>&1; then
      launchctl bootout "$domain/ai.sentfinder.$label"
    fi
    rm -f "$plist"
  done
  # Launch-at-login item written by the app (tauri-plugin-autostart) or by the installer.
  for label in SentFinder ai.sentfinder.app; do
    if launchctl print "$domain/$label" >/dev/null 2>&1; then launchctl bootout "$domain/$label" || true; fi
    rm -f "$agents/$label.plist"
  done
  pkill -x sentfinder-app 2>/dev/null || true
  for app in /Applications/SentFinder.app "$HOME/Applications/SentFinder.app"; do
    [[ -d $app ]] || continue
    if [[ -w ${app%/*} && -w $app ]]; then
      rm -rf "$app"
    else
      printf 'Could not remove %s; move it to Trash in Finder.\n' "$app" >&2
    fi
  done
  rm -f "$HOME/.local/bin/sentfinder"
  # Remove only the exact lines this installer (or the old source installer) added.
  for profile in "${ZDOTDIR:-$HOME}/.zshrc" "$HOME/.zprofile"; do
    [[ -f $profile ]] || continue
    temp=$(mktemp)
    awk '
      /^# SentFinder CLI( PATH)?$/ { marker = $0; next }
      marker != "" {
        if ($0 == "export PATH=\"$HOME/.local/bin:$PATH\"") { marker = ""; next }
        print marker; marker = ""
      }
      { print }
      END { if (marker != "") print marker }
    ' "$profile" > "$temp"
    if ! cmp -s "$profile" "$temp"; then command cp "$temp" "$profile"; fi
    rm -f "$temp"
  done
  printf '%s\n' 'Workspace data, build tools/cache, and manual MCP entries were left untouched.'
}

main </dev/null
