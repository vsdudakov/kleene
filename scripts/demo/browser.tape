# The terminal half of the browser demo; run by scripts/demo/browser.sh, which records the browser half.
Output docs/assets/browser-term.mp4
Set Shell zsh
Set FontSize 17
Set Width 980
Set Height 700
Set Padding 22
Set Theme "Builtin Dark"
Set TypingSpeed 40ms
Set Framerate 20
Env KLEENE_BROWSER_PROFILE "demo"
Hide
Type "cd ~/shop && clear && node -e 'console.log(Date.now())' > $DEMO_OUT/term-t0"
Enter
Sleep 300ms
Show
Type "kleene"
Enter
Sleep 3s
Type "the cart total is wrong when a quantity is more than one. open localhost:3000/cart in my browser, press Checkout, fix it, and check the total there again"
Sleep 400ms
Enter
Wait+Screen@240s /tokens sent/
Sleep 6s
