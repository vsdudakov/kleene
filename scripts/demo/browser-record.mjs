// Records what the browser shows during the browser demo (scripts/demo/browser.sh).
//
// Starts Chrome for Testing in a profile of its own with kleene's extension loaded, names that profile
// "demo" (so kleene works there and not in your own Chrome), opens the shop's cart, and saves a frame
// of the page kleene works in every 200 ms as <out>/<ms since start>.jpg until <out>/stop exists.
//
//   node browser-record.mjs <chrome binary> <extension dir> <out dir>
//
// Branded Google Chrome no longer loads an extension from the command line; Chrome for Testing does
// (`npx @puppeteer/browsers install chrome@stable`, or Playwright's chromium).
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [chrome, extension, out] = process.argv.slice(2);
if (!chrome || !extension || !out) {
  console.error("usage: node browser-record.mjs <chrome binary> <extension dir> <out dir>");
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const port = 9333;
const KLEENE = "jabbdhnnjliklkdnbkiedhmdfpjhgpjd"; // the extension's id, fixed by the key in its manifest
const profile = mkdtempSync(join(tmpdir(), "kleene-demo-"));
const browser = spawn(
  chrome,
  [
    `--user-data-dir=${profile}`,
    `--remote-debugging-port=${port}`,
    `--load-extension=${extension}`,
    "--headless=new",
    "--no-first-run",
    "--no-default-browser-check",
    "--window-size=760,700",
    "--hide-scrollbars",
    "about:blank",
  ],
  { stdio: "ignore" },
);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const targets = async () => (await fetch(`http://127.0.0.1:${port}/json/list`)).json();

// One DevTools session over a target's WebSocket: send(method, params) → result.
function session(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    let id = 0;
    const waiting = new Map();
    ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id && waiting.has(msg.id)) {
        const { ok, fail } = waiting.get(msg.id);
        waiting.delete(msg.id);
        msg.error ? fail(new Error(msg.error.message)) : ok(msg.result);
      }
    };
    ws.onerror = () => reject(new Error(`cannot connect to ${wsUrl}`));
    ws.onopen = () =>
      resolve({
        send: (method, params = {}) =>
          new Promise((ok, fail) => {
            waiting.set(++id, { ok, fail });
            ws.send(JSON.stringify({ id, method, params }));
          }),
        close: () => ws.close(),
      });
  });
}

let worker;
for (let i = 0; i < 50 && !worker; i++) {
  await sleep(200);
  try {
    worker = (await targets()).find((t) => t.type === "service_worker" && t.url.startsWith(`chrome-extension://${KLEENE}/`));
  } catch {}
}
if (!worker) throw new Error("kleene's extension did not start");
const sw = await session(worker.webSocketDebuggerUrl);
await sw.send("Runtime.evaluate", { expression: 'chrome.storage.local.set({ profile: "demo" })', awaitPromise: true });
const named = await sw.send("Runtime.evaluate", {
  expression: 'chrome.storage.local.get("profile").then((k) => k.profile)',
  awaitPromise: true,
});
if (named.result.value !== "demo") throw new Error("the profile was not named");
// The extension looks for kleene every 30 s; kleene starts later than this, so it is woken every 2 s.
const wake = () =>
  sw.send("Runtime.evaluate", { expression: 'chrome.alarms.create("look", { when: Date.now() })' }).catch(() => {});

const first = (await targets()).find((t) => t.type === "page");
const start = await session(first.webSocketDebuggerUrl);
await start.send("Page.navigate", { url: "http://localhost:3000/cart" });
start.close();

// The page shown is the newest tab of the shop: kleene opens its own, in its tab group.
const t0 = Date.now();
writeFileSync(join(out, "t0"), String(t0));
const sessions = new Map();
const order = [];
let woke = 0;
while (!existsSync(join(out, "stop"))) {
  try {
    for (const t of await targets()) {
      if (t.type === "page" && t.url.startsWith("http://localhost:3000") && !sessions.has(t.id)) {
        sessions.set(t.id, await session(t.webSocketDebuggerUrl));
        order.push(t.id);
      }
    }
    const live = new Set((await targets()).map((t) => t.id));
    const id = [...order].reverse().find((i) => live.has(i));
    if (id) {
      const shot = await sessions.get(id).send("Page.captureScreenshot", { format: "jpeg", quality: 85 });
      writeFileSync(join(out, `${Date.now() - t0}.jpg`), Buffer.from(shot.data, "base64"));
    }
  } catch {}
  if (Date.now() - t0 > woke + 2000) {
    woke = Date.now() - t0;
    wake();
  }
  await sleep(200);
}
for (const s of sessions.values()) s.close();
sw.close();
browser.kill();
