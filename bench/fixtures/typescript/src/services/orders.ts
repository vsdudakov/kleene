import type { NewOrder } from "../domain/models.js";
import type { OrderRepository } from "../storage/orders.js";
import { totalCents } from '../domain/pricing.js';
export class OrderService {
  constructor(private repository: OrderRepository) {}
  create(input: NewOrder) {
    if (!input || typeof input.customer !== 'string' || !input.customer.trim()) throw new Error('Customer required');
    const total = totalCents(input.lines);
    return this.repository.create(input.customer.trim(), total);
  }
  list() { return this.repository.list(); }
}
