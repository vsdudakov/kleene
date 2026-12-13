// kleene's hands in this browser. Every kleene that runs serves its tools on one of PORTS on 127.0.0.1
// (`kleene browser`); this service worker keeps a connection to each and does what they ask, in kleene's own
// tab group only: the person's other tabs are never read or touched.
import { page } from "./page.js";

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
  socket.onopen = () => status();
}

function connectAll() {
  for (const port of PORTS) connect(port);
}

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
    args: [name, args],
  });
  if (!frame) throw new Error("the page could not be reached");
  const value = frame.result;
  if (value && value.error) throw new Error(value.error);
  return value;
}

function describe(tab) {
  return `[${tab.id}] ${tab.title || "(no title)"} — ${tab.url || tab.pendingUrl || ""}${tab.active ? " (active)" : ""}`;
}

// ---- tools ----

async function run(tool, args) {
  switch (tool) {
    case "tabs": {
      const tabs = await ownTabs();
      return tabs.length ? tabs.map(describe).join("\n") : "kleene has no tabs: open one with open.";
    }
    case "open": {
      const tab = await chrome.tabs.create({ url: args.url || "about:blank", active: true });
      const existing = await groupId();
      if (existing === null) {
        const id = await chrome.tabs.group({ tabIds: [tab.id] });
        await chrome.tabGroups.update(id, { title: GROUP, color: "green" });
      } else {
        await chrome.tabs.group({ tabIds: [tab.id], groupId: existing });
      }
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
