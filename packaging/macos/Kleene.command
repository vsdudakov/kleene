#!/bin/sh
# Opened by Kleene.app in Terminal: puts `kleene` on the PATH (once, as a link to the program in the app), then
# leaves a shell where it is ready.
app=$(cd "$(dirname "$0")/../.." && pwd)
kleene="$app/Contents/MacOS/kleene"
link=/usr/local/bin/kleene
if [ "$(readlink "$link" 2>/dev/null)" != "$kleene" ]; then
  echo "Putting kleene on your PATH: $link -> $kleene"
  if ! { mkdir -p /usr/local/bin 2>/dev/null && ln -sfn "$kleene" "$link" 2>/dev/null; }; then
    echo "(That folder needs your password.)"
    sudo mkdir -p /usr/local/bin && sudo ln -sfn "$kleene" "$link"
  fi
fi
echo
"$kleene" --version
found=$(command -v kleene 2>/dev/null)
if [ -n "$found" ] && [ "$found" != "$link" ]; then
  echo "Note: another kleene comes first on your PATH: $found (remove it, or put /usr/local/bin before it)."
fi
echo "kleene is ready. In a project:  cd <your project>  then  kleene"
echo
cd "$HOME" || exit
exec "${SHELL:-/bin/zsh}" -l
