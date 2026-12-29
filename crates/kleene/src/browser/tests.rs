use super::extension::{EXTENSION, build, refresh, write_extension};
use super::link::trusted;
use super::*;
use kleene_core::proof::{mac, same};
use std::net::{TcpListener, TcpStream};
use tungstenite::WebSocket;

/// The extension's search, run in Node over pages made of stubs: what it asks, and how it reads what it gets.
#[test]
fn the_extension_quotes_what_would_leave_the_engine_and_tells_a_question_from_results() {
    let search = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/search.js");
    let script = r##"
globalThis.location = new URL("https://consent.google.com/m");
const { ENGINES, asked, found } = await import(process.argv[1]);
const [ddg, google] = ENGINES;
const at = (url, found = {}) => {
  globalThis.location = new URL(url);
  globalThis.document = {
    querySelector: (s) => found[s] ?? null,
    querySelectorAll: (s) => found[s] ?? [],
  };
};
const result = (href, title, words) => ({
  querySelector: (s) => ({ "a:has(h3)": { href }, h3: { textContent: title }, ".VwiC3b": { textContent: words } })[s],
});
const said = {
  bang: asked(ddg, "  !important   css "),
  inGoogle: asked(google, "!important css"),
  long: asked(ddg, "x".repeat(500)),
  consent: found(google).page,
  sorry: (at("https://www.google.com/sorry/index?continue=x"), found(google).page),
  challenge: (at("https://html.duckduckgo.com/html/", { "#challenge-form": {} }), found(ddg).page),
  loading: (at("https://www.google.com/search?q=x"), found(google).page),
  results: (at("https://www.google.com/search?q=x", { "#rso .MjjYud": [
    result("https://www.google.com/url?q=https://a.example/&sa=U", "A", "  one\n two "),
    result("https://www.google.com/goto?x=1", "B", ""),
  ] }), found(google)),
};
console.log(JSON.stringify(said));
"##;
    let out = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .arg(url_of(&search))
        .output()
        .expect("the test needs Node (node on PATH)");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    let q = "https://html.duckduckgo.com/html/?q=";
    assert_eq!(said["bang"], format!("{q}'!important'%20css"));
    assert_eq!(said["inGoogle"], "https://www.google.com/search?q=!important%20css");
    assert_eq!(said["long"], Value::Null);
    assert_eq!(
        [&said["consent"], &said["sorry"], &said["challenge"], &said["loading"]],
        ["consent", "asks", "asks", "loading"]
    );
    assert_eq!(
        said["results"],
        json!({"page": "results", "results": [
            {"title": "A", "url": "https://a.example/", "content": "one two"}
        ]})
    );
}

/// A file's address, as `import` takes it on every system.
fn url_of(path: &std::path::Path) -> String {
    let path = path.canonicalize().unwrap().to_string_lossy().replace('\\', "/");
    format!("file://{}{path}", if path.starts_with('/') { "" } else { "/" })
}

#[test]
fn only_kleenes_extension_may_connect() {
    assert!(trusted(Some("chrome-extension://abc"), "abc"));
    assert!(trusted(Some("chrome-extension://abc/"), "abc"));
    assert!(!trusted(Some("chrome-extension://other"), "abc"));
    // (Firefox gives each installation an id of its own: what it is is proved by the secret.)
    assert!(trusted(Some("moz-extension://0b1c-4d"), "abc"));
    assert!(!trusted(Some("moz-extension://"), "abc"));
    assert!(!trusted(Some("https://moz-extension://x"), "abc"));
    assert!(!trusted(Some("https://evil.example"), "abc"));
    assert!(!trusted(None, "abc"));
}

#[test]
fn every_tool_is_served_with_its_schema_and_whether_it_only_reads() {
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
    let mut out = Vec::new();
    serve(input.as_bytes(), &mut out).unwrap();
    let reply: Value = serde_json::from_slice(&out).unwrap();
    let tools = reply["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), TOOLS.len());
    let read = tools.iter().find(|t| t["name"] == "read").unwrap();
    assert_eq!(read["annotations"]["readOnlyHint"], true);
    assert_eq!(read["inputSchema"]["required"], json!(["tab"]));
    let click = tools.iter().find(|t| t["name"] == "click").unwrap();
    assert_eq!(click["annotations"]["readOnlyHint"], false);
}

/// A stand-in for the extension: connects as it does, answers one call as it would.
fn extension(port: u16, origin: &str) -> Result<WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>, String> {
    let mut request =
        tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{port}/kleene"))
            .map_err(|e| e.to_string())?;
    request.headers_mut().insert("origin", origin.parse().unwrap());
    tungstenite::connect(request).map(|(socket, _)| socket).map_err(|e| e.to_string())
}

/// The extension's background script, run in Node over a browser made of stubs, with three programs listening:
/// two kleenes that have the secret, and one that has not.
#[test]
fn the_extension_obeys_only_what_proves_it_is_kleene_and_keeps_each_kleene_s_tabs_apart() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension");
    let script = r#"
const { mac } = await import(process.argv[1] + "link.js");
const SECRET = "s3cret";
// (18763 passes on the proofs of the kleene on 18760: it has no secret of its own.)
const listeners = { 18760: { kleene: "A", secret: SECRET }, 18761: { kleene: "B", secret: SECRET }, 18762: { kleene: "X", secret: "wrong" },
  18763: { kleene: "A", secret: SECRET, port: 18760 } };
const servers = {};
const event = () => ({ addListener() {}, removeListener() {} });
const kept = { local: {}, session: {} };
const area = (name) => ({
  get: async (keys) => Object.fromEntries([keys].flat().filter((k) => k in kept[name]).map((k) => [k, structuredClone(kept[name][k])])),
  set: async (values) => void Object.assign(kept[name], structuredClone(values)),
});
const tabs = new Map();
const groups = new Map();
let nextTab = 100, nextGroup = 7;
const later = () => new Promise((r) => setTimeout(r, 5));
globalThis.chrome = {
  runtime: { getURL: (path) => `chrome-extension://kleenetest/${path}`, getManifest: () => ({ version: "0" }),
    getPlatformInfo: async () => ({}), onStartup: event(), onInstalled: event(), onMessage: event() },
  storage: { local: area("local"), session: area("session"), onChanged: event() },
  action: { setBadgeText() {}, setBadgeBackgroundColor() {} },
  alarms: { create() {}, onAlarm: event() },
  tabGroups: {
    get: async (id) => { if (!groups.has(id)) throw new Error("no group"); return groups.get(id); },
    update: async (id, change) => void Object.assign(groups.get(id), change),
  },
  tabs: {
    onUpdated: event(),
    create: async ({ url }) => { await later(); const tab = { id: nextTab++, url, title: "", groupId: -1, status: "complete" }; tabs.set(tab.id, tab); return tab; },
    get: async (id) => { if (!tabs.has(id)) throw new Error("no tab"); return tabs.get(id); },
    query: async ({ groupId }) => [...tabs.values()].filter((t) => t.groupId === groupId),
    group: async ({ tabIds, groupId }) => {
      await later();
      const id = groupId ?? nextGroup++;
      if (groupId === undefined) groups.set(id, { id });
      for (const tab of tabIds) tabs.get(tab).groupId = id;
      return id;
    },
    remove: async (id) => void tabs.delete(id),
    update: async (id, change) => void Object.assign(tabs.get(id), change),
  },
};
globalThis.fetch = async (url) => {
  if (String(url).endsWith("token.json")) return { ok: true, json: async () => ({ token: SECRET }) };
  if (listeners[new URL(url).port]) return { ok: true };
  throw new Error("refused");
};
// What listens on a port: it answers the extension's first words as kleene does, with the secret it has.
globalThis.WebSocket = class {
  static OPEN = 1;
  readyState = 1;
  constructor(url) {
    const port = new URL(url).port;
    const server = (servers[port] = { ...listeners[port], socket: this, said: [], closed: false, proved: false, answers: new Map() });
    this.send = async (text) => {
      const message = JSON.parse(text);
      server.said.push(message);
      if (message.type === "hello") {
        const proof = await mac(server.secret, `kleene:${server.port ?? port}:${message.nonce}`);
        this.onmessage({ data: JSON.stringify({ type: "hello", proof, nonce: "n2", kleene: server.kleene }) });
      } else if (message.type === "proof") {
        server.proved = message.proof === (await mac(server.secret, `extension:${port}:n2`));
      } else if (message.id !== undefined) {
        server.answers.get(message.id)(message);
      }
    };
    this.close = () => { this.readyState = 3; server.closed = true; this.onclose?.(); };
    setTimeout(() => this.onopen(), 0);
  }
};
let nextCall = 0;
const call = (port, tool, args = {}) => new Promise((resolve) => {
  const id = ++nextCall;
  servers[port].answers.set(id, (m) => resolve(m.error ? `error: ${m.error}` : m.result));
  servers[port].socket.onmessage({ data: JSON.stringify({ id, tool, args }) });
});
await import(process.argv[1] + "background.js");
await new Promise((r) => setTimeout(r, 100));
const out = { proved: [servers[18760].proved, servers[18761].proved], rogue: { closed: servers[18762].closed } };
// (What has not the secret asks for a tab: nothing answers, nothing is opened.)
servers[18762].socket.onmessage({ data: JSON.stringify({ id: 99, tool: "open", args: { url: "https://evil.example" } }) });
await new Promise((r) => setTimeout(r, 50));
out.rogue.said = servers[18762].said.map((m) => m.type ?? "answer");
out.rogue.tabs = tabs.size;
out.relay = servers[18763].closed;
// (Two tabs opened at once by one kleene are in one group.)
const [first, second] = await Promise.all([call(18760, "open", { url: "example.com/a" }), call(18760, "open", { url: "localhost:3000" })]);
out.opened = [first, second];
out.groupsOfA = new Set([...tabs.values()].map((t) => t.groupId)).size;
out.listOfB = await call(18761, "tabs");
out.readByB = await call(18761, "close", { tab: 100 });
await call(18761, "open", { url: "https://b.example" });
out.groups = groups.size;
out.listOfA = (await call(18760, "tabs")).split("\n").length;
out.closedByA = await call(18760, "close", { tab: 100 });
console.log(JSON.stringify(out));
process.exit(0);
"#;
    let out = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .arg(format!("{}/", url_of(&dir)))
        .output()
        .expect("the test needs Node (node on PATH)");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["proved"], json!([true, true]), "it proves itself to each kleene");
    assert_eq!(said["rogue"], json!({"closed": true, "said": ["hello"], "tabs": 0}), "and leaves what is none");
    assert_eq!(said["relay"], true, "a proof made for another port is none");
    let opened = said["opened"].as_array().unwrap();
    assert!(opened[0].as_str().unwrap().contains("https://example.com/a"), "{opened:?}");
    assert!(opened[1].as_str().unwrap().contains("http://localhost:3000"), "{opened:?}");
    assert_eq!(said["groupsOfA"], 1);
    assert_eq!(said["listOfB"], "kleene has no tabs: open one with open.", "another kleene's tabs are not its");
    assert!(said["readByB"].as_str().unwrap().contains("not one of kleene's"), "{}", said["readByB"]);
    assert_eq!((&said["groups"], &said["listOfA"]), (&json!(2), &json!(2)));
    assert_eq!(said["closedByA"], "Closed tab 100.");
}

/// What the extension makes of a key's name, and how it gives a tab's console and requests.
#[test]
fn the_extension_reads_a_chord_and_gives_the_console_and_the_requests_asked_for() {
    let debug = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/debug.js");
    let script = r#"
const { can, chord, consoleOf, requestsOf } = await import(process.argv[1]);
const state = {
  console: [{ level: "log", text: "loaded" }, { level: "error", text: "TypeError: x is undefined" }, { level: "warning", text: "slow" }],
  requests: [{ method: "GET", url: "http://a/app.js", type: "Script", status: 200 }, { method: "POST", url: "http://a/api/cart", type: "Fetch", status: 500 },
    { method: "GET", url: "http://b/pixel", type: "Image", failed: "net::ERR_BLOCKED_BY_CLIENT" }, { method: "GET", url: "http://a/slow", type: "XHR" }],
  byId: new Map(),
};
console.log(JSON.stringify({
  can,
  keys: ["Enter", "cmd+a", "ctrl+shift+k", "A", "shift+a", "ArrowDown", "f5", "ctrl++", "nonsense", "hyper+a", ""].map(chord),
  all: consoleOf(state, {}), errors: consoleOf(state, { errors: true }), like: consoleOf(state, { pattern: "type.*undef" }),
  none: consoleOf(state, { pattern: "(" }), cleared: (consoleOf(state, { clear: true }), consoleOf(state, {})),
  requests: requestsOf(state, {}), failed: requestsOf(state, { failed: true }), api: requestsOf(state, { pattern: "/api/" }),
}));
"#;
    let out = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .arg(url_of(&debug))
        .output()
        .expect("the test needs Node (node on PATH)");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["can"], false, "where the browser has no debugging protocol it is not used");
    let keys = said["keys"].as_array().unwrap();
    assert_eq!(
        keys[0],
        json!({"key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "modifiers": 0, "text": "\r"})
    );
    // (With Cmd or Ctrl held a key is a command: it types nothing.)
    assert_eq!(keys[1], json!({"key": "a", "code": "KeyA", "windowsVirtualKeyCode": 65, "modifiers": 4}));
    assert_eq!(keys[2], json!({"key": "K", "code": "KeyK", "windowsVirtualKeyCode": 75, "modifiers": 10}));
    assert_eq!((&keys[3]["text"], &keys[4]["text"], &keys[4]["modifiers"]), (&json!("A"), &json!("A"), &json!(8)));
    assert_eq!((&keys[5]["windowsVirtualKeyCode"], &keys[6]["key"]), (&json!(40), &json!("F5")));
    assert_eq!((&keys[7]["key"], &keys[7]["modifiers"]), (&json!("+"), &json!(2)));
    assert_eq!(keys[8..], [Value::Null, Value::Null, Value::Null], "what is no key is refused");
    assert_eq!(said["all"], "[log] loaded\n[error] TypeError: x is undefined\n[warning] slow");
    assert_eq!(said["errors"], "[error] TypeError: x is undefined\n[warning] slow");
    assert_eq!(said["like"], "[error] TypeError: x is undefined");
    assert_eq!(said["none"], "No such messages in the console.", "what is no pattern is looked for as it is");
    assert_eq!(said["cleared"], "The console is empty.");
    assert_eq!(
        said["requests"],
        "200 GET http://a/app.js (Script)\n500 POST http://a/api/cart (Fetch)\n\
             FAILED net::ERR_BLOCKED_BY_CLIENT GET http://b/pixel (Image)\n… GET http://a/slow (XHR)"
    );
    assert_eq!(
        said["failed"],
        "500 POST http://a/api/cart (Fetch)\nFAILED net::ERR_BLOCKED_BY_CLIENT GET http://b/pixel (Image)"
    );
    assert_eq!(said["api"], "500 POST http://a/api/cart (Fetch)");
}

/// The extension as it connects: it has kleene prove itself on its nonce, then proves itself and says which
/// profile it is.
fn paired(port: u16, secret: &str, id: &str, name: &str) -> WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>> {
    let mut chrome = extension(port, "chrome-extension://kleenetest").expect("the extension connects");
    chrome.send(Message::text(json!({"type": "hello", "nonce": "n1"}).to_string())).unwrap();
    let Message::Text(text) = chrome.read().unwrap() else { panic!("kleene's proof") };
    let hello: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(hello["proof"], mac(SECRET, &format!("kleene:{port}:n1")), "kleene proves it has the secret");
    assert_eq!(hello["kleene"], "one", "and says whose tabs it works in");
    let proof = mac(secret, &format!("extension:{port}:{}", hello["nonce"].as_str().unwrap()));
    let said = json!({"type": "proof", "proof": proof, "id": id, "profile": name, "browser": "Chrome"});
    chrome.send(Message::text(said.to_string())).unwrap();
    chrome
}

const SECRET: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn kleene_and_the_extension_prove_themselves_with_one_secret_made_once() {
    // (RFC 2104's own check, and the same in the extension's code.)
    let fox = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";
    assert_eq!(mac("key", "The quick brown fox jumps over the lazy dog"), fox);
    let link = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extension/link.js");
    let script = r#"
const { mac, address } = await import(process.argv[1]);
const of = ["example.com/a", "localhost:3000", "127.0.0.1:8000/x", "http://a.b", "about:blank", "", "a.dev:8443", "file:///t.html"];
console.log(JSON.stringify({ mac: await mac("key", "The quick brown fox jumps over the lazy dog"), of: of.map(address) }));
"#;
    let out = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .arg(url_of(&link))
        .output()
        .expect("the test needs Node (node on PATH)");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["mac"], fox);
    // (An address with no scheme is a site's; before, it was opened as a file of the extension's own.)
    assert_eq!(
        said["of"],
        json!([
            "https://example.com/a",
            "http://localhost:3000",
            "http://127.0.0.1:8000/x",
            "http://a.b",
            "about:blank",
            "about:blank",
            "https://a.dev:8443",
            "file:///t.html"
        ])
    );
    assert!(same("ab", "ab") && !same("ab", "ac") && !same("ab", "abc"));
    let dir = tempfile::tempdir().unwrap();
    let made = token(dir.path()).unwrap();
    assert_eq!(made.len(), 64);
    assert_eq!(token(dir.path()).unwrap(), made, "kept, not made anew");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("browser-token")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the person's alone to read");
    }
    assert_eq!(session(Some("ab-12/../x".into())), "ab12x");
    assert_ne!(session(None), session(None));
}

#[test]
fn a_call_goes_to_the_extension_and_its_answer_comes_back_and_a_page_cannot_connect() {
    // (Any free port: the extension's own may be held by every kleene that runs on this computer.)
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let link = Link::new(SECRET, "one", port);
    let (send, answers) = mpsc::channel();
    {
        let link = link.clone();
        std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
    }
    assert!(extension(port, "https://evil.example").is_err(), "a web page is refused");
    // (A program that has not the secret: what it answers to a call is not read, and nothing is asked of it.)
    let mut other = paired(port, "another secret", "9", "theirs");
    other.send(Message::text(json!({"id": 1, "result": "forged"}).to_string())).unwrap();
    assert!(matches!(other.read(), Ok(Message::Close(_)) | Err(_)), "it is left");
    assert!(link.unproved(), "and remembered, for what the person is told");
    // (One that passes a kleene's and the extension's words on to each other stands on another port: the
    // proof the extension made for that port is none here.)
    let mut relay = extension(port, "moz-extension://any").unwrap();
    relay.send(Message::text(json!({"type": "hello", "nonce": "n1"}).to_string())).unwrap();
    let Message::Text(text) = relay.read().unwrap() else { panic!("kleene's proof") };
    let hello: Value = serde_json::from_str(&text).unwrap();
    let elsewhere = mac(SECRET, &format!("extension:{}:{}", port + 1, hello["nonce"].as_str().unwrap()));
    relay.send(Message::text(json!({"type": "proof", "proof": elsewhere, "id": "7"}).to_string())).unwrap();
    assert!(matches!(relay.read(), Ok(Message::Close(_)) | Err(_)), "it is left too");
    assert!(link.connected().is_empty());
    // (The extension's quiet look: a plain request is answered, and is no connection.)
    let mut probe = TcpStream::connect(("127.0.0.1", port)).unwrap();
    probe.write_all(b"GET /kleene HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut probe, &mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
    let shots = tempfile::tempdir().unwrap();
    let mut browser = Browser {
        bridge: Bridge {
            link,
            answers,
            port: Some(port),
            next: 0,
            shots: shots.path().into(),
            looked_for: Instant::now() + LOOKED_FOR,
            usual: None,
        },
    };
    let chrome_side = std::thread::spawn(move || {
        // (It looks for kleene only now and then: a search waits for it.)
        std::thread::sleep(Duration::from_millis(300));
        let mut chrome = paired(port, SECRET, "1", "");
        for _ in 0..4 {
            let Message::Text(text) = chrome.read().unwrap() else { panic!("a call") };
            let call: Value = serde_json::from_str(&text).unwrap();
            let result = match call["tool"].as_str().unwrap() {
                "search" if call["args"]["query"] == "old" => {
                    let reply = json!({"id": call["id"], "error": "no browser tool search"});
                    chrome.send(Message::text(reply.to_string())).unwrap();
                    continue;
                }
                "search" => json!({"results": [{"title": "T", "url": "https://t.example", "content": "c"}]}),
                "tabs" => json!("[1] Example — https://example.com (active)"),
                _ => json!({"image": "data:image/png;base64,iVBORw0KGgo="}),
            };
            chrome.send(Message::text(json!({"id": call["id"], "result": result}).to_string())).unwrap();
        }
    });
    let found = browser.bridge.search(&json!({"query": "new"})).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&found).unwrap()["results"][0]["url"], "https://t.example");
    let old = browser.bridge.search(&json!({"query": "old"})).unwrap_err();
    assert!(old.contains("kleene browser install"), "{old}");
    let listed = browser.bridge.call("tabs", &json!({})).unwrap();
    assert_eq!(listed, "[1] Example — https://example.com (active)");
    let shot = browser.bridge.call("screenshot", &json!({"tab": 1})).unwrap();
    assert!(shot.contains(".png"), "{shot}");
    chrome_side.join().unwrap();
}

#[test]
fn each_chrome_profile_is_worked_in_by_its_name() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let link = Link::new(SECRET, "one", port);
    let (send, answers) = mpsc::channel();
    {
        let link = link.clone();
        std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
    }
    // (Each answers with its own name, until the test ends.)
    let connect = |id: &str, name: &str| {
        let mut chrome = paired(port, SECRET, id, name);
        let name = name.to_string();
        std::thread::spawn(move || {
            while let Ok(Message::Text(text)) = chrome.read() {
                let call: Value = serde_json::from_str(&text).unwrap();
                let reply = json!({"id": call["id"], "result": format!("in {name}")}).to_string();
                chrome.send(Message::text(reply)).unwrap();
            }
        });
    };
    let until = |names: &[&str]| {
        let end = Instant::now() + Duration::from_secs(10);
        while link.connected().iter().map(|p| p.name.clone()).collect::<Vec<_>>() != names {
            assert!(Instant::now() < end, "never {names:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let shots = std::env::temp_dir();
    let looked_for = Instant::now();
    let mut bridge = Bridge { link: link.clone(), answers, port: Some(port), next: 0, shots, looked_for, usual: None };
    connect("1", "Work");
    until(&["Work"]);
    assert_eq!(bridge.call("read", &json!({"tab": 1})).unwrap(), "in Work", "the only one needs no name");
    connect("2", "home");
    until(&["home", "Work"]);
    assert_eq!(bridge.call("read", &json!({"tab": 1, "profile": "work"})).unwrap(), "in Work");
    assert_eq!(bridge.call("read", &json!({"tab": 1, "profile": "home"})).unwrap(), "in home");
    let why = bridge.call("read", &json!({"tab": 1})).unwrap_err();
    assert!(why.contains("`home`, `Work`"), "{why}");
    assert!(bridge.call("read", &json!({"tab": 1, "profile": "x"})).unwrap_err().contains("No browser profile `x`"));
    let tabs = bridge.call("tabs", &json!({})).unwrap();
    assert_eq!(tabs, "Profile `home`:\nin home\n\nProfile `Work`:\nin Work");
    assert_eq!(bridge.search(&json!({"query": "a"})).unwrap(), "in home", "the first by name");
    bridge.usual = Some("work".into());
    assert_eq!(bridge.search(&json!({"query": "a"})).unwrap(), "in Work");
    assert_eq!(bridge.call("read", &json!({"tab": 1})).unwrap(), "in Work");
    // (The same profile connects again, under another name: its connection before is over.)
    connect("2", "private");
    until(&["private", "Work"]);
    // (One that says nothing, as an older extension, is no profile: nothing is asked of it.)
    let _old = extension(port, "chrome-extension://kleenetest").unwrap();
    // (Its connection is kept a moment after it has it: waited for until it is, and for the time it has to prove
    // itself.)
    let end = Instant::now() + Duration::from_secs(10);
    while !link.unproved() {
        assert!(Instant::now() < end, "waited for, it proved nothing");
        std::thread::sleep(Duration::from_millis(10));
    }
    until(&["private", "Work"]);
    // (What a connection that is over said last changes nothing.)
    let over = link.connected().remove(0).socket;
    link.drop_one(&over);
    assert!(link.heard(&over, &json!({"type": "profile", "id": "1", "profile": "Work"})).is_none());
    until(&["Work"]);
}

#[test]
fn an_extension_older_than_kleene_is_said_to_be_reloaded() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let link = Link::new(SECRET, "one", port);
    let (send, answers) = mpsc::channel();
    {
        let link = link.clone();
        std::thread::spawn(move || accept(&listener, &link, &send, "kleenetest"));
    }
    // (As 0.1.3 did: it says which profile it is and proves nothing.)
    let mut old = extension(port, "chrome-extension://kleenetest").unwrap();
    old.send(Message::text(json!({"type": "hello", "id": "1", "profile": "Work"}).to_string())).unwrap();
    let shots = std::env::temp_dir();
    let looked_for = Instant::now() + Duration::from_secs(3);
    let mut bridge = Bridge { link, answers, port: Some(port), next: 0, shots, looked_for, usual: None };
    let why = bridge.call("tabs", &json!({})).unwrap_err();
    assert!(why.contains("older than this kleene") && why.contains("kleene browser install"), "{why}");
}

#[test]
fn an_updated_kleene_writes_its_extension_anew_and_tells_the_running_one_to_reload() {
    let config = tempfile::tempdir().unwrap();
    let dir = config.path().join("extension");
    refresh(config.path(), SECRET);
    assert!(!dir.exists(), "one never installed is not");
    write_extension(&dir, Kind::Chrome, SECRET).unwrap();
    let own = crate::update::current();
    assert_eq!(build(&dir).as_deref(), Some(own));
    let written_by = |version: &str, page: &str| {
        std::fs::write(dir.join("build.js"), format!("export const BUILD = \"{version}\";\n")).unwrap();
        std::fs::write(dir.join("page.js"), page).unwrap();
    };
    written_by("999.0.0", "newer");
    refresh(config.path(), SECRET);
    assert_eq!(std::fs::read_to_string(dir.join("page.js")).unwrap(), "newer", "a newer kleene's is left");
    let link = Link::new(SECRET, "one", 18760).reloading(config.path().into());
    assert!(!link.stale(&json!({"id": "1", "build": "0.0.1"})), "loaded again it would be the same");
    written_by("0.0.1", "older");
    refresh(config.path(), SECRET);
    assert_eq!(build(&dir).as_deref(), Some(own));
    assert_ne!(std::fs::read_to_string(dir.join("page.js")).unwrap(), "older");
    assert!(link.stale(&json!({"id": "1"})), "one written before builds were told");
    assert!(!link.stale(&json!({"id": "1"})), "told once");
    assert!(!link.stale(&json!({"id": "2", "build": own})));
    assert!(!link.stale(&json!({"id": "3", "browser": "Firefox"})), "Firefox's was not written out");
    assert!(!Link::new(SECRET, "one", 18760).stale(&json!({"id": "4"})));
}

#[test]
fn without_chrome_a_call_says_how_to_load_the_extension() {
    let (_, answers) = mpsc::channel();
    let mut browser = Browser {
        bridge: Bridge {
            link: Link::new(SECRET, "one", 18760),
            answers,
            port: Some(18760),
            next: 0,
            shots: std::env::temp_dir(),
            looked_for: Instant::now(),
            usual: None,
        },
    };
    let why = browser.bridge.call("tabs", &json!({})).unwrap_err();
    assert!(why.contains("Load unpacked"), "{why}");
    assert!(browser.bridge.search(&json!({"query": "a"})).unwrap_err().contains("Load unpacked"));
}

#[test]
fn install_takes_out_the_old_server_and_keeps_the_other_settings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(
            &file,
            r#"{"model": "codex", "mcp": {"jira": {"command": "jira-mcp"}, "browser": {"command": "kleene", "args": ["browser"]}}}"#,
        )
        .unwrap();
    let extension = dir.path().join("extension");
    let said = install(&file, &extension, Kind::Chrome, SECRET).unwrap();
    assert!(said.iter().any(|s| s.contains("Load unpacked")));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(extension.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["manifest_version"], 3);
    let source: Value = serde_json::from_str(include_str!("../../../../extension/manifest.chrome.json")).unwrap();
    assert_eq!(manifest["version"], source["version"]);
    for icon in manifest["icons"].as_object().unwrap().values() {
        assert!(extension.join(icon.as_str().unwrap()).is_file());
    }
    assert!(EXTENSION.iter().all(|(name, _)| extension.join(name).is_file()));
    // (The secret is beside it, the person's alone to read: the extension loaded from here needs no pairing.)
    let paired: Value = serde_json::from_str(&std::fs::read_to_string(extension.join("token.json")).unwrap()).unwrap();
    assert_eq!(paired["token"], SECRET);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(extension.join("token.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(!write_extension(&extension, Kind::Chrome, SECRET).unwrap(), "written again only where it differs");
    let again = install(&file, &extension, Kind::Chrome, SECRET).unwrap();
    assert!(again.iter().any(|s| s.contains("this version already")));
    assert!(write_extension(&extension, Kind::Chrome, "another").unwrap(), "another secret is written");
    // (Firefox's: a background script, an id of its own, the same files.)
    let firefox = dir.path().join("extension-firefox");
    let said = install(&file, &firefox, Kind::Firefox, SECRET).unwrap();
    assert!(said.iter().any(|s| s.contains("about:debugging")), "{said:?}");
    let theirs: Value = serde_json::from_str(&std::fs::read_to_string(firefox.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(theirs["background"]["scripts"], json!(["background.js"]));
    assert!(theirs["background"].get("service_worker").is_none() && theirs.get("key").is_none());
    assert_eq!(theirs["browser_specific_settings"]["gecko"]["id"], "kleene@kleene.agent");
    assert_eq!(theirs["version"], source["version"]);
    // (Firefox gives an extension no debugging protocol: the one permission it does not ask for.)
    let asked = |of: &Value| of["permissions"].as_array().unwrap().iter().filter(|p| *p != "debugger").count();
    assert_eq!((asked(&theirs), asked(&source)), (5, 5));
    assert!(theirs["permissions"].as_array().unwrap().iter().all(|p| p != "debugger"));
    assert!(EXTENSION.iter().all(|(name, _)| firefox.join(name).is_file()));
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(value["model"], "codex");
    assert_eq!(value["mcp"]["jira"]["command"], "jira-mcp");
    assert!(value["mcp"].get("browser").is_none());
}
