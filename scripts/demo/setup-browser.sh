#!/bin/sh
# The project the browser demo is recorded in (scripts/demo/browser.sh): a shop whose cart page
# shows a total that ignores the quantity. Made in ~/shop, which must not exist yet;
# `npm start` serves it on http://localhost:3000.
set -eu
D="$HOME/shop"
if [ -e "$D" ]; then
  echo "$D exists: remove it first" >&2
  exit 1
fi
mkdir -p "$D/src" "$D/public" "$D/test"
cd "$D"

cat > package.json <<'J'
{
  "name": "shop",
  "private": true,
  "type": "module",
  "scripts": { "start": "node server.js", "test": "node --test" }
}
J

cat > server.js <<'J'
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join } from "node:path";

const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css" };

createServer(async (req, res) => {
  const url = req.url.split("?")[0];
  const path = url === "/" || url === "/cart" ? "/public/index.html" : url;
  try {
    const body = await readFile(join(import.meta.dirname, path));
    res.writeHead(200, { "content-type": types[extname(path)] ?? "text/plain", "cache-control": "no-store" });
    res.end(body);
  } catch {
    res.writeHead(404).end("not found");
  }
}).listen(3000, () => console.log("shop on http://localhost:3000"));
J

cat > src/pricing.js <<'J'
// Cart pricing: the sum of the lines.

export function lineTotal(item) {
  return item.price;
}

export function cartTotal(items) {
  return items.reduce((sum, item) => sum + lineTotal(item), 0);
}

export const money = (n) => `$${n.toFixed(2)}`;
J

cat > public/index.html <<'J'
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Shop · Cart</title>
<style>
  body { font: 16px/1.5 system-ui, sans-serif; margin: 0; background: #f6f7f9; color: #1c1d21; }
  header { background: #1c1d21; color: #fff; padding: 14px 28px; font-weight: 600; }
  main { max-width: 520px; margin: 28px auto; background: #fff; border-radius: 12px; padding: 24px 28px;
         box-shadow: 0 1px 3px rgba(0,0,0,.08); }
  h1 { font-size: 22px; margin: 0 0 16px; }
  table { width: 100%; border-collapse: collapse; }
  td, th { padding: 10px 0; border-bottom: 1px solid #eceef2; text-align: left; }
  td:last-child, th:last-child { text-align: right; }
  button { margin-top: 20px; width: 100%; padding: 12px; font-size: 16px; border: 0; border-radius: 8px;
           background: #2563eb; color: #fff; cursor: pointer; }
  #summary { margin-top: 18px; font-size: 18px; display: none; }
  #summary strong { font-size: 22px; }
</style>
</head>
<body>
<header>Shop</header>
<main>
  <h1>Your cart</h1>
  <table>
    <thead><tr><th>Item</th><th>Qty</th><th>Price</th></tr></thead>
    <tbody id="lines"></tbody>
  </table>
  <button id="checkout">Checkout</button>
  <p id="summary">Total to pay: <strong id="total"></strong></p>
</main>
<script type="module">
  import { cartTotal, money } from "/src/pricing.js";
  const cart = [
    { name: "Coffee beans, 1 kg", price: 12, quantity: 3 },
    { name: "Paper filters", price: 4.5, quantity: 1 },
  ];
  document.getElementById("lines").innerHTML = cart
    .map((i) => `<tr><td>${i.name}</td><td>${i.quantity}</td><td>${money(i.price)}</td></tr>`)
    .join("");
  document.getElementById("checkout").onclick = () => {
    document.getElementById("total").textContent = money(cartTotal(cart));
    document.getElementById("summary").style.display = "block";
  };
</script>
</body>
</html>
J

cat > test/pricing.test.js <<'J'
import { test } from "node:test";
import assert from "node:assert/strict";
import { cartTotal } from "../src/pricing.js";

test("the total of one item", () => {
  assert.equal(cartTotal([{ price: 4.5, quantity: 1 }]), 4.5);
});
J

git init -q
git add -A
git -c user.name=demo -c user.email=demo@example.com commit -qm shop
