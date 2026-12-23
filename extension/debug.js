// The browser's own debugging protocol on kleene's tabs (Chrome's `chrome.debugger`; Firefox has none, and there
// kleene acts by the page's own events alone). With it a click, a key and typed text are the browser's real input,
// as a person's are, which a page cannot tell from theirs; the page's console and its requests are kept for kleene
// to read; a screenshot is taken of a tab without bringing it to the front; and a dialog a page opens (alert,
// confirm), which would stop it, is answered and said.
const api = globalThis.browser ?? globalThis.chrome;

export const can = !!api?.debugger;

// How much of a tab's console and of its requests is kept: the last of each.
const KEPT = 500;
const attached = new Map(); // tabId -> what is kept of the tab

const send = (tabId, method, params = {}) => api.debugger.sendCommand({ tabId }, method, params);

// Attaches to the tab (the browser says so in a bar under the address) and begins to keep its console and its
// requests; what is kept of it. Whose tab it is, is kept too: a kleene that is gone lets go of its tabs.
export async function attach(tabId, kleene) {
  const before = attached.get(tabId);
  if (before) return before;
  try {
    await api.debugger.attach({ tabId }, "1.3");
  } catch (error) {
    // (Attached by this extension before its background script was started anew: taken again.)
    if (!/already attached/i.test(String(error?.message ?? error))) throw error;
    await api.debugger.detach({ tabId }).catch(() => {});
    await api.debugger.attach({ tabId }, "1.3");
  }
  const state = { kleene, console: [], requests: [], byId: new Map(), dialogs: [] };
  attached.set(tabId, state);
  await Promise.all(["Runtime.enable", "Log.enable", "Network.enable", "Page.enable"].map((m) => send(tabId, m)));
  // (A tab behind another takes input as the one in front does.)
  await send(tabId, "Emulation.setFocusEmulationEnabled", { enabled: true }).catch(() => {});
  return state;
}

// Whose tab it is, of those attached to.
export const owner = (tabId) => attached.get(tabId)?.kleene;

// Lets go of one tab: it is kleene's no more (the person took it out of the group), and what its pages ask from
// now on is the person's to answer.
export function leave(tabId) {
  if (!attached.delete(tabId)) return;
  api.debugger.detach({ tabId }).catch(() => {});
}

// Lets go of the tabs of a kleene that is gone: the browser's bar goes with the last of them.
export function release(kleene) {
  for (const [tabId, state] of attached) {
    if (state.kleene !== kleene) continue;
    attached.delete(tabId);
    api.debugger.detach({ tabId }).catch(() => {});
  }
}

const keep = (list, item) => {
  list.push(item);
  if (list.length > KEPT) list.splice(0, list.length - KEPT);
};

// A value logged, as the console shows it: an object by its first properties.
const shown = (arg) => {
  if (arg.value !== undefined) return typeof arg.value === "string" ? arg.value : JSON.stringify(arg.value);
  const inside = arg.preview?.properties;
  if (inside && arg.subtype !== "error") {
    const array = arg.subtype === "array";
    const parts = inside.map((p) => (array ? p.value : `${p.name}: ${p.type === "string" ? JSON.stringify(p.value) : p.value}`));
    if (arg.preview.overflow) parts.push("…");
    return array ? `[${parts.join(", ")}]` : `{${parts.join(", ")}}`;
  }
  return arg.description ?? arg.unserializableValue ?? arg.type;
};

if (can) {
  api.debugger.onDetach.addListener((source) => attached.delete(source.tabId));
  api.debugger.onEvent.addListener((source, method, params) => {
    const state = attached.get(source.tabId);
    if (!state) return;
    switch (method) {
      case "Runtime.consoleAPICalled":
        keep(state.console, { level: params.type, text: params.args.map(shown).join(" ") });
        break;
      case "Runtime.exceptionThrown": {
        const details = params.exceptionDetails;
        const where = details.url ? ` (${details.url}:${details.lineNumber + 1})` : "";
        keep(state.console, { level: "error", text: (details.exception?.description ?? details.text) + where });
        break;
      }
      case "Log.entryAdded":
        keep(state.console, {
          level: params.entry.level,
          text: params.entry.text + (params.entry.url ? ` (${params.entry.url})` : ""),
        });
        break;
      case "Page.frameNavigated":
        if (!params.frame.parentId) keep(state.console, { level: "page", text: `— ${params.frame.url} —` });
        break;
      case "Network.requestWillBeSent": {
        const request = { method: params.request.method, url: params.request.url, type: params.type || "" };
        state.byId.set(params.requestId, request);
        keep(state.requests, request);
        if (state.byId.size > KEPT * 2) state.byId.delete(state.byId.keys().next().value);
        break;
      }
      case "Network.responseReceived": {
        const request = state.byId.get(params.requestId);
        if (request) request.status = params.response.status;
        break;
      }
      case "Network.loadingFailed": {
        const request = state.byId.get(params.requestId);
        if (request && !params.canceled) request.failed = params.errorText || "failed";
        break;
      }
      case "Page.javascriptDialogOpening":
        // (A page with a dialog open does nothing else, and no person is looking at it: it is answered.)
        state.dialogs.push(`${params.type} "${params.message}"`);
        send(source.tabId, "Page.handleJavaScriptDialog", { accept: true }).catch(() => {});
        break;
      default:
    }
  });
}

// The dialogs the tab's pages opened since they were last said, each answered with OK: for the result of the call
// that met them.
export function dialogs(tabId) {
  const state = attached.get(tabId);
  if (!state || !state.dialogs.length) return "";
  const said = state.dialogs.splice(0).join("; ");
  return `\n(The page opened a dialog, answered with OK: ${said})`;
}

const matching = (pattern) => {
  if (!pattern) return () => true;
  let like;
  try {
    like = new RegExp(pattern, "i");
  } catch {
    const plain = String(pattern).toLowerCase();
    return (text) => text.toLowerCase().includes(plain);
  }
  return (text) => like.test(text);
};

// The tab's console since kleene opened it: every message, or the errors and warnings alone, or those like a
// pattern; the newest last.
export function consoleOf(state, { pattern, errors, clear }) {
  const like = matching(pattern);
  const lines = state.console
    .filter((m) => !errors || ["error", "warning", "assert"].includes(m.level))
    .map((m) => `[${m.level}] ${m.text}`)
    .filter(like);
  if (clear) state.console.length = 0;
  if (!lines.length) return errors || pattern ? "No such messages in the console." : "The console is empty.";
  return lines.slice(-200).join("\n").slice(-20000);
}

// The tab's requests since kleene opened it: every one, or those that failed (no answer, or 400 and over), or
// those whose address is like a pattern.
export function requestsOf(state, { pattern, failed, clear }) {
  const like = matching(pattern);
  const lines = state.requests
    .filter((r) => !failed || r.failed || r.status >= 400)
    .filter((r) => like(r.url))
    .map((r) => `${r.failed ? `FAILED ${r.failed}` : (r.status ?? "…")} ${r.method} ${r.url.slice(0, 300)}${r.type ? ` (${r.type})` : ""}`);
  if (clear) {
    state.requests.length = 0;
    state.byId.clear();
  }
  if (!lines.length) return failed || pattern ? "No such requests." : "No requests yet.";
  return lines.slice(-200).join("\n").slice(-20000);
}

const BUTTONS = { left: "left", right: "right", middle: "middle" };

// The mouse moved to a point of the page's window, and pressed there: once, twice, or with another button.
export async function mouse(tabId, x, y, { button = "left", count = 1, press = true } = {}) {
  const at = { x, y, button: "none", buttons: 0 };
  await send(tabId, "Input.dispatchMouseEvent", { type: "mouseMoved", ...at });
  if (!press) return;
  const held = { x, y, button: BUTTONS[button] || "left", clickCount: count };
  for (let n = 1; n <= count; n++) {
    await send(tabId, "Input.dispatchMouseEvent", { type: "mousePressed", ...held, clickCount: n });
    await send(tabId, "Input.dispatchMouseEvent", { type: "mouseReleased", ...held, clickCount: n });
  }
}

// Text typed where the page's focus is, as one insertion: fields and rich editors take it as typing.
export const insert = (tabId, text) => send(tabId, "Input.insertText", { text });

// The keys with a name, and the code the browser gives each.
const KEYS = {
  enter: ["Enter", 13, "\r"], tab: ["Tab", 9], escape: ["Escape", 27], esc: ["Escape", 27],
  backspace: ["Backspace", 8], delete: ["Delete", 46], space: [" ", 32, " "],
  arrowup: ["ArrowUp", 38], arrowdown: ["ArrowDown", 40], arrowleft: ["ArrowLeft", 37], arrowright: ["ArrowRight", 39],
  up: ["ArrowUp", 38], down: ["ArrowDown", 40], left: ["ArrowLeft", 37], right: ["ArrowRight", 39],
  home: ["Home", 36], end: ["End", 35], pageup: ["PageUp", 33], pagedown: ["PageDown", 34], insert: ["Insert", 45],
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`f${i + 1}`, [`F${i + 1}`, 112 + i]])),
};
const CODES = { " ": "Space", ArrowUp: "ArrowUp" };
const MODIFIERS = { alt: 1, option: 1, ctrl: 2, control: 2, meta: 4, cmd: 4, command: 4, win: 4, shift: 8 };

// What a key or a chord is to the browser: `Enter`, `ArrowDown`, `a`, `cmd+a`, `ctrl+shift+k`. None for what is
// no key.
export function chord(said) {
  const words = String(said || "").trim().split("+").map((w) => w.trim());
  // (`+` itself, alone or last: `ctrl++`.)
  if (words.length > 1 && words.at(-1) === "" && words.at(-2) === "") words.splice(-2, 2, "+");
  const last = words.pop();
  if (!last) return null;
  let modifiers = 0;
  for (const word of words) {
    const bit = MODIFIERS[word.toLowerCase()];
    if (!bit) return null;
    modifiers |= bit;
  }
  const named = KEYS[last.toLowerCase()];
  if (named) {
    const [key, code, text] = named;
    return { key, code: CODES[key] ?? key, windowsVirtualKeyCode: code, modifiers, text: modifiers & ~8 ? undefined : text };
  }
  if ([...last].length !== 1) return null;
  const upper = last.toUpperCase();
  const letter = /^[a-z]$/i.test(last);
  const code = letter ? `Key${upper}` : /^\d$/.test(last) ? `Digit${last}` : "";
  const key = modifiers & 8 && letter ? upper : last;
  // (With Ctrl, Alt or Cmd held a key types nothing: it is a command.)
  const text = modifiers & ~8 ? undefined : key;
  return { key, code, windowsVirtualKeyCode: letter || /^\d$/.test(last) ? upper.charCodeAt(0) : 0, modifiers, text };
}

// What a script gives in the page's own world, as JSON; a promise is waited for. (Not held back by the page's
// content security policy, as a script put into the page is.)
export async function evaluate(tabId, code) {
  const params = { expression: code, awaitPromise: true, returnByValue: true, userGesture: true };
  const { result, exceptionDetails } = await send(tabId, "Runtime.evaluate", params);
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
  return JSON.stringify(result.value === undefined ? null : result.value);
}

// A key pressed and let go where the page's focus is.
export async function press(tabId, key) {
  const { text, ...event } = key;
  await send(tabId, "Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...event, ...(text ? { text } : {}) });
  await send(tabId, "Input.dispatchKeyEvent", { type: "keyUp", ...event });
}

// What the tab shows, as a PNG with one pixel for each of the page's own: a point of the picture is a point a
// click can name. The tab stays where it is, behind the person's own.
export async function shot(tabId) {
  const { cssVisualViewport: view } = await send(tabId, "Page.getLayoutMetrics");
  const ratio = (await send(tabId, "Runtime.evaluate", { expression: "devicePixelRatio", returnByValue: true })).result.value || 1;
  const clip = { x: view.pageX, y: view.pageY, width: view.clientWidth, height: view.clientHeight, scale: 1 / ratio };
  const { data } = await send(tabId, "Page.captureScreenshot", { format: "png", clip, captureBeyondViewport: false });
  return `data:image/png;base64,${data}`;
}
