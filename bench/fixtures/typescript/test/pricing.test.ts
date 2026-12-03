import { test } from 'node:test';
import assert from 'node:assert/strict';
import { totalCents } from '../src/domain/pricing.js';
test('sums line quantities in cents', () => {
  assert.equal(totalCents([{ sku: 'notebook', quantity: 3 }, { sku: 'pen', quantity: 2 }]), 2400);
});
test('rejects empty, unknown and fractional quantities', () => {
  for (const lines of [[], [{ sku: 'missing', quantity: 1 }], [{ sku: 'pen', quantity: 0 }], [{ sku: 'pen', quantity: 1.5 }]]) assert.throws(() => totalCents(lines));
});
