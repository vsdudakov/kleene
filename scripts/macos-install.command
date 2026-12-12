#!/bin/sh
# Installs kleene from this disk image: copies it to /usr/local/bin and lets macOS run it.
# kleene is not signed with an Apple developer certificate, so macOS asks before it runs this file:
# right-click it and choose Open (or System Settings → Privacy & Security → Open Anyway).
set -e
here=$(cd "$(dirname "$0")" && pwd)
to=/usr/local/bin
echo "Installing kleene to $to (your password is asked for if that folder needs it)."
if [ -w "$to" ] || { [ ! -e "$to" ] && mkdir -p "$to" 2>/dev/null; }; then
  cp "$here/kleene" "$to/kleene"
  xattr -d com.apple.quarantine "$to/kleene" 2>/dev/null || true
else
  sudo mkdir -p "$to"
  sudo cp "$here/kleene" "$to/kleene"
  sudo xattr -d com.apple.quarantine "$to/kleene" 2>/dev/null || true
fi
echo
"$to/kleene" --version
echo "Done. In a terminal: cd your project, then  kleene --model claude"
