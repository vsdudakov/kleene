// What the extension's connection to kleene rests on, with nothing of the browser in it (tried in Node).

const bytes = (text) => new TextEncoder().encode(text);

// HMAC-SHA256 of `text` under `secret`, in hex: what kleene and the extension prove to each other with. Both know
// the secret (`kleene browser install` writes it beside the extension); neither sends it.
export async function mac(secret, text) {
  const key = await crypto.subtle.importKey("raw", bytes(secret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const signed = new Uint8Array(await crypto.subtle.sign("HMAC", key, bytes(text)));
  return [...signed].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// Said once, for the other side to prove itself on.
export function nonce() {
  return [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// An address as the browser takes it. One with no scheme is a site's: `example.com/a` is https, and a computer
// named by its number or `localhost`, with or without a port, is http (`localhost:3000` has no scheme: what stands
// before its colon is a host). Opened as it is, it would be a file of the extension's own.
export function address(where) {
  const text = String(where ?? "").trim();
  if (!text) return "about:blank";
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(text) || /^(about|data|blob|view-source|mailto):/i.test(text)) return text;
  const host = text.split(/[/?#]/)[0].replace(/:\d+$/, "").toLowerCase();
  const local =
    host === "localhost" || host.endsWith(".localhost") || /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.startsWith("[");
  return `${local ? "http" : "https"}://${text}`;
}
