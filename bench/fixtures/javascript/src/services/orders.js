import { totalCents } from '../domain/pricing.js';
export class OrderService {
  constructor(repository) { this.repository = repository; }
  create(input) {
    if (!input || typeof input.customer !== 'string' || !input.customer.trim()) throw new Error('Customer required');
    const total = totalCents(input.lines);
    return this.repository.create(input.customer.trim(), total);
  }
  list() { return this.repository.list(); }
}
