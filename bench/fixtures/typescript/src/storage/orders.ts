import type { Order } from "../domain/models.js";
import { existsSync, readFileSync, writeFileSync, mkdirSync, renameSync } from 'node:fs';
import { dirname } from 'node:path';
export class OrderRepository {
  private path: string;
  private orders: Order[];
  constructor(path: string) {
    this.path = path;
    this.orders = existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : [];
  }
  list() { return this.orders.slice().reverse(); }
  create(customer: string, total_cents: number) {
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
