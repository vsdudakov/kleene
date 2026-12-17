# kleene's README demo: Claude fixes a bug, Codex commits it in the same conversation.
# Needs: vhs and gifsicle, a signed-in `claude` and `codex`, and the project made by scripts/demo/setup.sh.
# Run from the repository root: sh scripts/demo/setup.sh && vhs scripts/demo/demo.tape &&
#   gifsicle -O3 --lossy=40 --colors 64 docs/assets/demo-raw.gif -o docs/assets/demo.gif && rm docs/assets/demo-raw.gif
Output docs/assets/demo-raw.gif
Set Shell zsh
Set FontSize 18
Set Width 1280
Set Height 760
Set Padding 24
Set Theme "Builtin Dark"
Set TypingSpeed 40ms
Set Framerate 20
Hide
Type "cd ~/shop && clear"
Enter
Sleep 1s
Show
Type "kleene"
Enter
Sleep 3s
Type "the cart total is wrong when a quantity is more than one, fix it and run the tests"
Sleep 400ms
Enter
Wait+Screen@120s /tokens sent/
Sleep 4s
Type "/model codex"
Sleep 400ms
Enter
Sleep 2s
Type "commit the fix"
Sleep 400ms
Enter
Wait+Screen@120s /\[master [0-9a-f]{7}\]/
Wait+Screen@60s /model calls[^\n]*\n(.|\n)*model calls|Committed|committed/
Sleep 5s
