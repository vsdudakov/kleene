import type { NewOrder, Order, Product } from './types';
async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api${path}`, init);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.json();
}
export const api = {
  products: () => request<Product[]>('/products'),
  orders: () => request<Order[]>('/orders'),
  createOrder: (order: NewOrder) => request<Order>('/orders', {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(order),
  }),
};
