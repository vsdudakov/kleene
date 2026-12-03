import { existsSync, readFileSync, writeFileSync, mkdirSync, renameSync } from 'node:fs';
import { dirname } from 'node:path';
export class OrderRepository {
  constructor(path) {
    this.path = path;
    this.orders = existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : [];
  }
  list() { return this.orders.slice().reverse(); }
  create(customer, total_cents) {
    const id = this.orders.reduce((largest, order) => Math.max(largest, order.id), 0) + 1;
    const order = { id, customer, total_cents };
    const next = [...this.orders, order];
    mkdirSync(dirname(this.path), { recursive: true });
    writeFileSync(this.path + '.tmp', JSON.stringify(next));
    renameSync(this.path + '.tmp', this.path);
    this.orders = next;
    return order;
  }
}
