// kleene's hands in this browser. Every kleene whose task uses the browser listens on one of PORTS on
// 127.0.0.1; this service worker keeps a connection to each and does what they ask, in kleene's own
// tab group only: the person's other tabs are never read or touched.
import { page } from "./page.js";
import { ENGINES, asked, found } from "./search.js";

const PORTS = Array.from({ length: 10 }, (_, i) => 18760 + i);
const GROUP = "kleene";
const sockets = new Map(); // port -> WebSocket

// ---- connections ----

async function connect(port) {
  if (sockets.has(port)) return;
  // A quiet look first: a fetch that fails is caught, a WebSocket that fails is an error in the extension's
  // list, for every port, every 30 s.
  sockets.set(port, null);
  try {
    await fetch(`http://127.0.0.1:${port}/kleene`, { cache: "no-store" });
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
  sockets.set(port, socket);
  socket.onmessage = async (event) => {
    let call;
    try {
      call = JSON.parse(event.data);
    } catch {
      return;
    }
    let reply;
    try {
      reply = { id: call.id, result: await run(call.tool, call.args || {}) };
    } catch (error) {
      reply = { id: call.id, error: String(error && error.message ? error.message : error) };
    }
    if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(reply));
  };
  socket.onclose = () => {
    sockets.delete(port);
    status();
  };
  socket.onerror = () => {};
  socket.onopen = async () => {
    status();
    await introduce(socket);
  };
}

function connectAll() {
  for (const port of PORTS) connect(port);
}

// Which Chrome profile this is, by the name given in the popup: kleene may be connected to several. The id stays
// when the name changes, and tells a profile that connects again from another one.
async function introduce(socket) {
  const kept = await chrome.storage.local.get(["id", "profile"]);
  if (socket.readyState !== WebSocket.OPEN) return;
  socket.send(JSON.stringify({ type: "hello", id: await ownId(kept.id), profile: kept.profile || "" }));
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
  if (area !== "local" || !changes.profile) return;
  for (const socket of sockets.values()) if (socket) introduce(socket);
});

function status() {
  const open = [...sockets.values()].filter((s) => s && s.readyState === WebSocket.OPEN).length;
  chrome.action.setBadgeText({ text: open ? String(open) : "" });
  chrome.action.setBadgeBackgroundColor({ color: "#2f6f4e" });
  chrome.storage.session?.set({ connected: open });
}

// A connection that talks keeps the service worker awake (Chrome 116+); a ping every 20 s keeps it talking.
setInterval(() => {
  for (const socket of sockets.values()) {
    if (socket && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ type: "ping" }));
  }
}, 20000);
// Asleep with nobody connected, it is woken to look again.
chrome.alarms.create("look", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(connectAll);
chrome.runtime.onStartup.addListener(connectAll);
chrome.runtime.onInstalled.addListener(connectAll);
chrome.runtime.onMessage.addListener((message, _sender, respond) => {
  if (message === "status") {
    connectAll();
    respond({ connected: [...sockets.values()].filter((s) => s && s.readyState === WebSocket.OPEN).length });
  }
});
connectAll();

// ---- kleene's tabs ----

async function groupId() {
  const groups = await chrome.tabGroups.query({ title: GROUP });
  return groups.length ? groups[0].id : null;
}

async function ownTabs() {
  const id = await groupId();
  if (id === null) return [];
  return chrome.tabs.query({ groupId: id });
}

async function ownTab(id) {
  const tabId = Number(id);
  if (!Number.isInteger(tabId)) throw new Error("`tab` is a tab's id, from tabs or open");
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  const group = await groupId();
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

async function newTab(url, active) {
  const tab = await chrome.tabs.create({ url, active });
  try {
    const existing = await groupId();
    const id = await chrome.tabs.group({
      tabIds: [tab.id],
      ...(existing === null ? {} : { groupId: existing }),
    });
    await chrome.tabGroups.update(id, { title: GROUP, color: "cyan" });
  } catch (error) {
    // (The group may go as the tab is added to it. A tab outside the group would be nobody's to close.)
    await chrome.tabs.remove(tab.id).catch(() => {});
    throw error;
  }
  return tab;
}

// ---- searching ----

// How long an engine that asked whether a person is searching is let be, and how long one is waited for.
const PAUSE = 5 * 60 * 1000;
const WAIT = 15000;

// What the first engine that answers finds. Its tab stays behind the person's own, and is closed after it. An engine
// that asked whether a person is searching is skipped for a while: asked again at once, it asks again.
async function search(query) {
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
      tab = await newTab(url, false);
      const page = await answer(tab.id, engine);
      if (page.page === "results") return { results: page.results };
      if (page.page === "asks") {
        paused[engine.name] = Date.now() + PAUSE;
        await chrome.storage.session.set({ paused });
        failed.push(`${engine.name} asks whether a person is searching (answer it in Chrome; skipped for 5 min)`);
      } else if (page.page === "consent") {
        failed.push(`${engine.name} asks to accept its cookies: accept them once in Chrome`);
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

// ---- tools ----

async function run(tool, args) {
  switch (tool) {
    case "tabs": {
      const tabs = await ownTabs();
      return tabs.length ? tabs.map(describe).join("\n") : "kleene has no tabs: open one with open.";
    }
    case "open": {
      const tab = await newTab(args.url || "about:blank", true);
      if (args.url) await loaded(tab.id);
      return describe(await chrome.tabs.get(tab.id));
    }
    case "navigate": {
      const tab = await ownTab(args.tab);
      const where = String(args.url || "");
      if (where === "back") await chrome.tabs.goBack(tab.id);
      else if (where === "forward") await chrome.tabs.goForward(tab.id);
      else if (where === "reload") await chrome.tabs.reload(tab.id);
      else await chrome.tabs.update(tab.id, { url: /^[a-z]+:/i.test(where) ? where : `https://${where}` });
      await new Promise((r) => setTimeout(r, 300));
      await loaded(tab.id);
      return describe(await chrome.tabs.get(tab.id));
    }
    case "search":
      return search(String(args.query || ""));
    case "read":
      return inPage((await ownTab(args.tab)).id, "read", { interactive: !!args.interactive });
    case "find":
      return inPage((await ownTab(args.tab)).id, "find", { query: String(args.query || "") });
    case "click":
    case "type":
    case "press":
    case "scroll":
    case "wait": {
      const tab = await ownTab(args.tab);
      const said = await inPage(tab.id, tool, args);
      if (tool === "click" || (tool === "type" && args.submit) || (tool === "press" && args.key === "Enter")) {
        await new Promise((r) => setTimeout(r, 500));
        await loaded(tab.id, 10000);
      }
      return said;
    }
    case "javascript": {
      const tab = await ownTab(args.tab);
      const [frame] = await chrome.scripting.executeScript({
        target: { tabId: tab.id },
        world: "MAIN",
        func: (code) => {
          try {
            // eslint-disable-next-line no-eval
            const value = (0, eval)(code);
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
      const tab = await ownTab(args.tab);
      await chrome.tabs.update(tab.id, { active: true });
      await chrome.windows.update(tab.windowId, { focused: true });
      await new Promise((r) => setTimeout(r, 300));
      return { image: await chrome.tabs.captureVisibleTab(tab.windowId, { format: "png" }) };
    }
    case "close": {
      const tab = await ownTab(args.tab);
      await chrome.tabs.remove(tab.id);
      return `Closed tab ${tab.id}.`;
    }
    default:
      throw new Error(`no browser tool ${tool}`);
  }
}
