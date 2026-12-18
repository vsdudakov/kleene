// (Firefox names the same interface `browser`.)
const api = globalThis.browser ?? globalThis.chrome;

api.runtime.sendMessage("status").then((answer) => {
  const state = document.getElementById("state");
  const pill = document.getElementById("pill");
  const n = (answer && answer.connected) || 0;
  if (n) {
    pill.className = "pill on";
    pill.textContent = n === 1 ? "Connected" : `${n} sessions`;
    state.textContent = n === 1 ? "kleene is using this browser." : `${n} kleene sessions are using this browser.`;
  } else if (answer && !answer.paired) {
    pill.className = "pill off";
    pill.textContent = "Not set up";
    state.textContent = "Run `kleene browser install` in a terminal and load the extension from the folder it names.";
  } else {
    pill.className = "pill off";
    pill.textContent = "Idle";
    state.textContent = "No kleene is using the browser now. It connects when a task needs the browser.";
  }
});

// Kept as it is typed: a popup closes at the first click outside it.
const profile = document.getElementById("profile");
api.storage.local.get("profile").then((kept) => {
  profile.value = kept.profile || "";
});
profile.addEventListener("input", () => api.storage.local.set({ profile: profile.value.trim() }));
