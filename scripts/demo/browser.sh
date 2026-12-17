#!/bin/sh
# Records the README's browser demo: kleene in the terminal finds a wrong total in the shop's cart page,
# fixes it, and checks it again in the browser. Writes docs/assets/demo-browser.gif.
#
#   CHROME=<Chrome for Testing binary> sh scripts/demo/browser.sh      (from the repository root)
#
# Needs: vhs, gifsicle, ffmpeg, Python with Pillow, Node, a signed-in `claude`, and no ~/shop
# (scripts/demo/setup-browser.sh makes it). Your own Chrome is not used: the browser is Chrome for
# Testing in a profile of its own, named "demo", and kleene is told to work there.
set -eu
: "${CHROME:?set CHROME to a Chrome for Testing binary}"
ROOT=$(pwd)
DEMO_OUT=$(mktemp -d)
export DEMO_OUT

sh scripts/demo/setup-browser.sh
(cd "$HOME/shop" && exec node server.js) > "$DEMO_OUT/server.log" 2>&1 &
SERVER=$!
node scripts/demo/browser-record.mjs "$CHROME" "$ROOT/extension" "$DEMO_OUT/frames" &
RECORDER=$!
sleep 4

vhs scripts/demo/browser.tape
cp "$DEMO_OUT/term-t0" "$DEMO_OUT/frames/term-t0"
touch "$DEMO_OUT/frames/stop"
wait "$RECORDER"
kill "$SERVER"

python3 scripts/demo/browser-compose.py docs/assets/browser-term.mp4 "$DEMO_OUT/frames" "$DEMO_OUT/demo.mp4"
ffmpeg -v error -y -i "$DEMO_OUT/demo.mp4" \
  -vf "fps=10,scale=1300:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=64[p];[b][p]paletteuse=dither=bayer:bayer_scale=5" \
  "$DEMO_OUT/raw.gif"
gifsicle -O3 --lossy=70 "$DEMO_OUT/raw.gif" -o docs/assets/demo-browser.gif
rm docs/assets/browser-term.mp4
echo "docs/assets/demo-browser.gif; the parts are in $DEMO_OUT"
