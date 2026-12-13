chrome.runtime.sendMessage("status", (answer) => {
  const state = document.getElementById("state");
  const n = (answer && answer.connected) || 0;
  if (n) {
    state.className = "on";
    state.textContent = n === 1 ? "Connected to kleene." : `Connected to ${n} kleene sessions.`;
  } else {
    state.className = "off";
    state.innerHTML = "No kleene is running with the browser's tools. Run <code>kleene browser install</code> once, then start kleene.";
  }
});
