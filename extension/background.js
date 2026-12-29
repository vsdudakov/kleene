// kleene's hands in this browser. Every kleene whose task uses the browser listens on one of PORTS on
// 127.0.0.1; this background script keeps a connection to each and does what they ask, each in its own
// tab group only: the person's other tabs, and another kleene's, are never read or touched.
import { BUILD } from "./build.js";
import * as debug from "./debug.js";
import { address, mac, nonce } from "./link.js";
import { page } from "./page.js";
import { ENGINES, asked, found } from "./search.js";

// (Firefox names the same interface `browser`.)
const chrome = globalThis.browser ?? globalThis.chrome;
const BROWSER = chrome.runtime.getURL("").startsWith("moz-extension:") ? "Firefox" : "Chrome";
const PORTS = Array.from({ length: 10 }, (_, i) => 18760 + i);
const GROUP = "kleene";
const sockets = new Map(); // port -> { socket, kleene } (null while the port is looked at)
let running = 0; // (The calls being answered, of every kleene.)
let reload = false; // (Asked to load itself again: done when nothing runs.)

// ---- connections ----

// What only this person's kleene and this extension know: `kleene browser install` makes it and writes it beside
// the extension (token.json). An extension loaded from anywhere else has none, and connects to nothing.
async function secret() {
  try {
    const kept = await fetch(chrome.runtime.getURL("token.json"), { cache: "no-store" });
    if (kept.ok) return String((await kept.json()).token || "");
  } catch {
    // (Not written by kleene.)
  }
  return "";
}

async function connect(port) {
  if (sockets.has(port)) return;
  sockets.set(port, null);
  const key = await secret();
  if (!key) {
    sockets.delete(port);
    return;
  }
  // A quiet look first: a fetch that fails is caught, a WebSocket that fails is an error in the extension's
  // list, for every port, every time. (Its answer is not read: only whether there is one.)
  try {
    await fetch(`http://127.0.0.1:${port}/kleene`, { cache: "no-store", mode: "no-cors" });
  } catch {
    sockets.delete(port);
    return;
  }
  let socket;
  try {
    socket = new WebSocket(`ws://127.0.0.1:${port}/kleene`);
  } catch {
    sockets.delete(port);
    return;
  }
  const link = { socket, kleene: null };
  sockets.set(port, link);
  const said = nonce();
  const send = (message) => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify(message));
  // Any program may listen on a port: nothing is done for one that has not proved it is this person's kleene, and
  // one that does not in 5 s is left. Each proof is of the port too: a program on another port that passes on what
  // a kleene and the extension say to each other has proofs made for that kleene's port, not its own.
  const unproved = setTimeout(() => socket.close(), 5000);
  socket.onmessage = async (event) => {
    let call;
    try {
      call = JSON.parse(event.data);
    } catch {
      return;
    }
    if (!link.kleene) {
      const kleene = typeof call.kleene === "string" && call.kleene;
      if (call.type !== "hello" || !kleene || call.proof !== (await mac(key, `kleene:${port}:${said}`))) {
        socket.close();
        return;
      }
      clearTimeout(unproved);
      const kept = await chrome.storage.local.get(["id", "profile"]);
      const proof = await mac(key, `extension:${port}:${call.nonce}`);
      link.kleene = kleene;
      send({ type: "proof", proof, id: await ownId(kept.id), profile: kept.profile || "", browser: BROWSER, build: BUILD });
      status();
      return;
    }
    // (A newer kleene wrote the extension's files anew: they are what runs once no kleene waits for an answer.)
    if (call.type === "reload") reload = true;
    if (reload && !running) chrome.runtime.reload();
    if (call.type || call.id === undefined) return;
    let reply;
    running += 1;
    try {
      reply = { id: call.id, result: await run(call.tool, call.args || {}, link.kleene) };
    } catch (error) {
      reply = { id: call.id, error: String(error && error.message ? error.message : error) };
    }
    running -= 1;
    send(reply);
    if (reload && !running) chrome.runtime.reload();
  };
  socket.onclose = () => {
    clearTimeout(unproved);
    if (sockets.get(port) === link) sockets.delete(port);
    // (The last connection of a kleene gone: its tabs are let go of, and the browser's bar with them.)
    if (link.kleene && !open().some((l) => l.kleene === link.kleene)) debug.release(link.kleene);
    status();
  };
  socket.onerror = () => {};
  socket.onopen = () => send({ type: "hello", nonce: said });
}

function connectAll() {
  for (const port of PORTS) connect(port);
}

// The connections to a kleene that proved itself.
function open() {
  return [...sockets.values()].filter((l) => l && l.kleene && l.socket.readyState === WebSocket.OPEN);
}

// Which profile of the browser this is, by the name given in the popup: kleene may be connected to several. The id
// stays when the name changes, and tells a profile that connects again from another one.
async function introduce() {
  const kept = await chrome.storage.local.get(["id", "profile"]);
  const said = JSON.stringify({ type: "profile", id: await ownId(kept.id), profile: kept.profile || "" });
  for (const link of open()) link.socket.send(said);
}

let made; // (Several connections open at once: one id for all.)
async function ownId(kept) {
  if (kept) return kept;
  if (!made) {
    made = crypto.randomUUID();
    await chrome.storage.local.set({ id: made });
  }
  return made;
}

chrome.storage.onChanged.addListener((changes, area) => {
  if (area === "local" && changes.profile) introduce();
});

function status() {
  const n = open().length;
  chrome.action.setBadgeText({ text: n ? String(n) : "" });
  chrome.action.setBadgeBackgroundColor({ color: "#2f6f4e" });
  chrome.storage.session?.set({ connected: n });
}

// A connection that talks keeps the background script awake (Chrome 116+); a ping every 20 s keeps it talking, and
// a call of the browser's own keeps Firefox's from being put to sleep with a call at work.
setInterval(() => {
  const all = open();
  for (const link of all) link.socket.send(JSON.stringify({ type: "ping" }));
  if (all.length) chrome.runtime.getPlatformInfo().catch(() => {});
}, 20000);
// While it is awake, a kleene that has just begun to listen (a background agent's first use of the browser, a
// server started anew) is found in 3 s; asleep with nobody connected, it is woken every 30 s to look again.
setInterval(connectAll, 3000);
chrome.alarms.create("look", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(connectAll);
chrome.runtime.onStartup.addListener(connectAll);
chrome.runtime.onInstalled.addListener(connectAll);
chrome.runtime.onMessage.addListener((message, _sender, respond) => {
  if (message !== "status") return undefined;
  connectAll();
  secret().then((key) => respond({ connected: open().length, paired: !!key }));
  return true;
});
connectAll();

// ---- kleene's tabs ----

// Each kleene has a tab group of its own, kept by the group's id: two kleenes at work never see, move or close
// each other's tabs. (The groups have one title; which is whose is kept for the browser's session.)
async function groupId(kleene) {
  const { groups = {} } = await chrome.storage.session.get("groups");
  const id = groups[kleene];
  if (id === undefined) return null;
  const group = await chrome.tabGroups.get(id).catch(() => null);
  return group ? id : null;
}

async function ownTabs(kleene) {
  const id = await groupId(kleene);
  if (id === null) return [];
  return chrome.tabs.query({ groupId: id });
}

// A tab the person took out of kleene's group is theirs again: the debugging protocol lets go of it, and a dialog
// its pages open is answered by nobody but them.
chrome.tabs.onUpdated.addListener(async (tabId, change) => {
  if (change.groupId === undefined) return;
  const kleene = debug.owner(tabId);
  if (kleene === undefined) return;
  if ((await groupId(kleene)) !== change.groupId) debug.leave(tabId);
});

// One tab does one thing at a time: of two agents that type into it at once, each focuses its field and types
// there before the other begins.
const turns = new Map(); // tabId -> the last thing asked of it
function inTurn(tabId, work) {
  const next = (turns.get(tabId) ?? Promise.resolve()).then(work, work);
  const settled = next.catch(() => {});
  turns.set(tabId, settled);
  settled.then(() => {
    if (turns.get(tabId) === settled) turns.delete(tabId);
  });
  return next;
}

async function ownTab(id, kleene) {
  const tabId = Number(id);
  if (!Number.isInteger(tabId)) throw new Error("`tab` is a tab's id, from tabs or open");
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  const group = await groupId(kleene);
  if (!tab || group === null || tab.groupId !== group) {
    throw new Error(`Tab ${id} is not one of kleene's: open one with open, or list them with tabs`);
  }
  return tab;
}

function loaded(tabId, timeout = 30000) {
  return new Promise((resolve) => {
    const done = () => {
      chrome.tabs.onUpdated.removeListener(listener);
      clearTimeout(timer);
      resolve();
    };
    const listener = (id, change) => {
      if (id === tabId && change.status === "complete") done();
    };
    const timer = setTimeout(done, timeout);
    chrome.tabs.onUpdated.addListener(listener);
    chrome.tabs.get(tabId).then((t) => t.status === "complete" && done(), done);
  });
}

async function inPage(tabId, name, args = {}) {
  const [frame] = await chrome.scripting.executeScript({
    target: { tabId },
    func: page,
    args: [name, args, chrome.runtime.getManifest().version],
  });
  if (!frame) throw new Error("the page could not be reached");
  const value = frame.result;
  if (value && value.error) throw new Error(value.error);
  return value;
}

function describe(tab) {
  return `[${tab.id}] ${tab.title || "(no title)"} — ${tab.url || tab.pendingUrl || ""}${tab.active ? " (active)" : ""}`;
}

// A new tab in the kleene's group. One at a time: two opened at once would each find no group and make one, and the
// tab in the group not kept would be nobody's.
let grouping = Promise.resolve();
function newTab(url, active, kleene) {
  const made = grouping.then(async () => {
    const tab = await chrome.tabs.create({ url, active });
    try {
      const existing = await groupId(kleene);
      const id = await chrome.tabs.group({
        tabIds: [tab.id],
        ...(existing === null ? {} : { groupId: existing }),
      });
      if (existing === null) {
        await chrome.tabGroups.update(id, { title: GROUP, color: "cyan" });
        const { groups = {} } = await chrome.storage.session.get("groups");
        groups[kleene] = id;
        await chrome.storage.session.set({ groups });
      }
    } catch (error) {
      // (The group may go as the tab is added to it. A tab outside the group would be nobody's to close.)
      await chrome.tabs.remove(tab.id).catch(() => {});
      throw error;
    }
    return tab;
  });
  grouping = made.catch(() => {});
  return made;
}

// ---- searching ----

// How long an engine that asked whether a person is searching is let be, and how long one is waited for.
const PAUSE = 5 * 60 * 1000;
const WAIT = 15000;

// What the first engine that answers finds. Its tab stays behind the person's own, and is closed after it. An engine
// that asked whether a person is searching is skipped for a while: asked again at once, it asks again.
async function search(query, kleene) {
  const failed = [];
  const { paused = {} } = await chrome.storage.session.get("paused");
  for (const engine of ENGINES) {
    const left = (paused[engine.name] || 0) - Date.now();
    if (left > 0) {
      failed.push(`${engine.name} asked whether a person is searching: skipped for ${Math.ceil(left / 60000)} min`);
      continue;
    }
    const url = asked(engine, query);
    if (!url) {
      failed.push(`${engine.name}: the query is longer than its ${engine.most} characters`);
      continue;
    }
    let tab;
    try {
      tab = await newTab(url, false, kleene);
      const page = await answer(tab.id, engine);
      if (page.page === "results") return { results: page.results };
      if (page.page === "asks") {
        paused[engine.name] = Date.now() + PAUSE;
        await chrome.storage.session.set({ paused });
        failed.push(`${engine.name} asks whether a person is searching (answer it in the browser; skipped for 5 min)`);
      } else if (page.page === "consent") {
        failed.push(`${engine.name} asks to accept its cookies: accept them once in the browser`);
      } else {
        failed.push(`${engine.name} gave no page of results in ${WAIT / 1000} s`);
      }
    } catch (error) {
      failed.push(`${engine.name}: ${error?.message ?? error}`);
    } finally {
      if (tab) await chrome.tabs.remove(tab.id).catch(() => {});
    }
  }
  throw new Error(failed.join("; "));
}

// What the engine's page in the tab is, looked at as it loads: the results are read once they stop growing or the
// page is loaded, not after all its pictures; a question is told at once.
async function answer(tabId, engine) {
  const until = Date.now() + WAIT;
  let last = { page: "loading", results: [] };
  let error;
  while (Date.now() < until) {
    await new Promise((r) => setTimeout(r, 250));
    try {
      const [frame] = await chrome.scripting.executeScript({ target: { tabId }, func: found, args: [engine] });
      const page = frame?.result;
      // (The page before the engine's is the new tab's: it may not be reached; the engine's comes after it.)
      if (!page) continue;
      error = undefined;
      const done = (await chrome.tabs.get(tabId)).status === "complete";
      if (page.page === "asks" || page.page === "consent") return page;
      if (page.page === "results" && (done || page.results.length === last.results.length)) return page;
      last = page;
    } catch (e) {
      error = e;
    }
  }
  if (error) throw error;
  return last;
}

// ---- input ----

// A click, typed text or a key in the tab. With the browser's debugging protocol it is the browser's own input, as a
// person's: the page takes it as theirs (events it trusts, a rich editor's own handling of typing, the browser's
// own Tab and Enter). Without it, or where it would not reach the element (one under something else, a list of
// options, a date), it is the page's events made by hand.
async function input(tab, tool, args, kleene) {
  const state = tool === "scroll" || tool === "wait" ? null : await debugged(tab, kleene);
  if (!state) {
    if (args.x != null) throw new Error(`a click at a point ${WITHOUT}: name the element`);
    return inPage(tab.id, tool, args);
  }
  if (tool === "click") {
    const options = { button: args.button, count: args.double ? 2 : 1 };
    if (args.x != null && args.y != null) {
      await debug.mouse(tab.id, Number(args.x), Number(args.y), options);
      return `Clicked at (${args.x}, ${args.y})`;
    }
    const at = await inPage(tab.id, "point", { ...args, click: true });
    if (at.covered) return inPage(tab.id, "click", args);
    await debug.mouse(tab.id, at.x, at.y, options);
    return `Clicked ${at.line}`;
  }
  if (tool === "type") {
    const field = await inPage(tab.id, "focus", args);
    if (!field.typed) return inPage(tab.id, "type", args);
    const value = String(args.value ?? "");
    // (What was in the field is selected: typing replaces it, and Delete alone empties it.)
    if (value) await debug.insert(tab.id, value);
    else await debug.press(tab.id, debug.chord("Delete"));
    if (args.submit) await debug.press(tab.id, debug.chord("Enter"));
    const line = await inPage(tab.id, "line", args).catch(() => field.line);
    return `Typed into ${line}${args.submit ? " and pressed Enter" : ""}`;
  }
  const key = debug.chord(args.key);
  if (!key) throw new Error(`No key \`${args.key}\`: a key's name (Enter, Escape, Tab, ArrowDown, Backspace, a) or a chord (cmd+a, ctrl+shift+k)`);
  await debug.press(tab.id, key);
  return `Pressed ${args.key}`;
}

// ---- tools ----

// What is kept of the tab under the browser's debugging protocol, attached to at its first use; none where the
// browser has no such protocol for extensions (Firefox), or will not attach (another extension holds the tab).
async function debugged(tab, kleene) {
  if (!debug.can) return null;
  try {
    return await debug.attach(tab.id, kleene);
  } catch {
    return null;
  }
}

const WITHOUT = "needs the browser's debugging protocol, which this browser does not give an extension";

async function run(tool, args, kleene) {
  const said = await act(tool, args, kleene);
  return typeof said === "string" && args.tab != null ? said + debug.dialogs(Number(args.tab)) : said;
}

async function act(tool, args, kleene) {
  switch (tool) {
    case "tabs": {
      const tabs = await ownTabs(kleene);
      return tabs.length ? tabs.map(describe).join("\n") : "kleene has no tabs: open one with open.";
    }
    case "open": {
      // (Opened empty and attached to before the page is asked for: its console and requests are kept from the
      // first.)
      const first = debug.can && args.url;
      const tab = await newTab(first ? "about:blank" : address(args.url), true, kleene);
      if (first && (await debugged(tab, kleene))) await new Promise((r) => setTimeout(r, 50));
      if (first) {
        await chrome.tabs.update(tab.id, { url: address(args.url) });
        await new Promise((r) => setTimeout(r, 300));
      }
      if (args.url) await loaded(tab.id);
      return describe(await chrome.tabs.get(tab.id)) + debug.dialogs(tab.id);
    }
    case "navigate": {
      const tab = await ownTab(args.tab, kleene);
      const where = String(args.url || "");
      if (where === "back") await chrome.tabs.goBack(tab.id);
      else if (where === "forward") await chrome.tabs.goForward(tab.id);
      else if (where === "reload") await chrome.tabs.reload(tab.id);
      else await chrome.tabs.update(tab.id, { url: address(where) });
      await new Promise((r) => setTimeout(r, 300));
      await loaded(tab.id);
      return describe(await chrome.tabs.get(tab.id));
    }
    case "search":
      return search(String(args.query || ""), kleene);
    case "read":
      return inPage((await ownTab(args.tab, kleene)).id, "read", { interactive: !!args.interactive });
    case "find":
      return inPage((await ownTab(args.tab, kleene)).id, "find", { query: String(args.query || "") });
    case "console":
    case "network": {
      const tab = await ownTab(args.tab, kleene);
      const state = await debugged(tab, kleene);
      if (!state) throw new Error(`${tool} ${WITHOUT}`);
      return tool === "console" ? debug.consoleOf(state, args) : debug.requestsOf(state, args);
    }
    case "hover": {
      const tab = await ownTab(args.tab, kleene);
      if (!(await debugged(tab, kleene))) throw new Error(`hover ${WITHOUT}`);
      const at = args.x != null && args.y != null ? { x: Number(args.x), y: Number(args.y) } : await inPage(tab.id, "point", args);
      await debug.mouse(tab.id, at.x, at.y, { press: false });
      await new Promise((r) => setTimeout(r, 200));
      return `The mouse is over ${at.line ?? `(${at.x}, ${at.y})`}`;
    }
    case "click":
    case "type":
    case "press":
    case "scroll":
    case "wait": {
      const tab = await ownTab(args.tab, kleene);
      // (Whose tab it is, looked at again when its turn comes: taken out of the group while it waited, it is the
      // person's, and nothing is done in it.)
      const said = await inTurn(tab.id, async () => input(await ownTab(args.tab, kleene), tool, args, kleene));
      if (tool === "click" || (tool === "type" && args.submit) || (tool === "press" && /enter$/i.test(String(args.key)))) {
        await new Promise((r) => setTimeout(r, 500));
        await loaded(tab.id, 10000);
      }
      return said;
    }
    case "javascript": {
      const tab = await ownTab(args.tab, kleene);
      if (await debugged(tab, kleene)) return debug.evaluate(tab.id, String(args.code || ""));
      const [frame] = await chrome.scripting.executeScript({
        target: { tabId: tab.id },
        world: "MAIN",
        func: async (code) => {
          try {
            // (A promise is waited for: what it comes to is the value, and what it fails with the error.)
            // eslint-disable-next-line no-eval
            const value = await (0, eval)(code);
            return { value: JSON.stringify(value === undefined ? null : value) };
          } catch (e) {
            return { error: String(e) };
          }
        },
        args: [String(args.code || "")],
      });
      if (frame.result.error) throw new Error(frame.result.error);
      return frame.result.value;
    }
    case "screenshot": {
      const tab = await ownTab(args.tab, kleene);
      // (Taken where the tab is, behind the person's own; brought to the front only where it cannot be.)
      if (await debugged(tab, kleene)) {
        const image = await debug.shot(tab.id).catch(() => null);
        if (image) return { image };
      }
      await chrome.tabs.update(tab.id, { active: true });
      await chrome.windows.update(tab.windowId, { focused: true });
      await new Promise((r) => setTimeout(r, 300));
      // (What is in front is what is taken: a tab of the person's they went to meanwhile is not kleene's to see.)
      const [front] = await chrome.tabs.query({ active: true, windowId: tab.windowId });
      if (front?.id !== tab.id) throw new Error(`Tab ${tab.id} is not in front any more: nothing was taken, try again`);
      const image = await chrome.tabs.captureVisibleTab(tab.windowId, { format: "png" });
      const [still] = await chrome.tabs.query({ active: true, windowId: tab.windowId });
      if (still?.id !== tab.id) throw new Error(`Tab ${tab.id} is not in front any more: nothing was taken, try again`);
      return { image };
    }
    case "close": {
      const tab = await ownTab(args.tab, kleene);
      await chrome.tabs.remove(tab.id);
      return `Closed tab ${tab.id}.`;
    }
    default:
      throw new Error(`no browser tool ${tool}`);
  }
}
