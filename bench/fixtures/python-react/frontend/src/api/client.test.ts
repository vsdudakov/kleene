import { afterEach, expect, test, vi } from 'vitest';
import { api } from './client';
afterEach(() => vi.unstubAllGlobals());
test('posts order to the backend route', async () => {
  const fetch = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ id: 1 }) });
  vi.stubGlobal('fetch', fetch);
  const body = { customer: 'Alice', lines: [{ sku: 'pen', quantity: 2 }] };
  await api.createOrder(body);
  expect(fetch).toHaveBeenCalledWith('/api/orders', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
});
test('rejects failed requests', async () => {
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: false, status: 503 }));
  await expect(api.orders()).rejects.toThrow('HTTP 503');
});
