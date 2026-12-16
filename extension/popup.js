chrome.runtime.sendMessage("status", (answer) => {
  const state = document.getElementById("state");
  const n = (answer && answer.connected) || 0;
  if (n) {
    state.className = "on";
    state.textContent = n === 1 ? "Connected to kleene." : `Connected to ${n} kleene sessions.`;
  } else {
    state.className = "off";
    state.innerHTML = "No kleene is using the browser now. kleene connects when a task needs the browser.";
  }
});

// Kept as it is typed: a popup closes at the first click outside it.
const profile = document.getElementById("profile");
chrome.storage.local.get("profile").then((kept) => {
  profile.value = kept.profile || "";
});
profile.addEventListener("input", () => chrome.storage.local.set({ profile: profile.value.trim() }));
