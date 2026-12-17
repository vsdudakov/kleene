#!/bin/sh
# The project the README's demo is recorded in (scripts/demo/demo.tape): a cart whose total
# ignores the quantity, and tests that say so. Made in ~/shop, which must not exist yet.
set -eu
D="$HOME/shop"
if [ -e "$D" ]; then
  echo "$D exists: remove it first" >&2
  exit 1
fi
mkdir -p "$D/src" "$D/test"
cd "$D"
cat > package.json <<'J'
{
  "name": "shop",
  "private": true,
  "type": "module",
  "scripts": { "test": "node --test" }
}
J
cat > src/pricing.js <<'J'
// Cart pricing: subtotal, discount and tax.

export const TAX_RATE = 0.2;

export function subtotal(items) {
  return items.reduce((sum, item) => sum + item.price, 0);
}

export function discount(amount, code) {
  if (code === "SAVE10") return amount * 0.1;
  return 0;
}

export function total(items, code) {
  const sub = subtotal(items);
  const afterDiscount = sub - discount(sub, code);
  return Math.round(afterDiscount * (1 + TAX_RATE) * 100) / 100;
}
J
cat > test/pricing.test.js <<'J'
import { test } from "node:test";
import assert from "node:assert/strict";
import { subtotal, total } from "../src/pricing.js";

test("subtotal of one item", () => {
  assert.equal(subtotal([{ price: 12, quantity: 1 }]), 12);
});

test("subtotal counts the quantity", () => {
  assert.equal(subtotal([{ price: 12, quantity: 3 }]), 36);
});

test("total with a discount code and tax", () => {
  assert.equal(total([{ price: 10, quantity: 2 }], "SAVE10"), 21.6);
});
J
git init -q
git add -A
git -c user.name=demo -c user.email=demo@example.com commit -qm shop
