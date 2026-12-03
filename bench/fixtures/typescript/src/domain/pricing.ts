import type { Line } from "./models.js";
export const prices = new Map([['notebook', 700], ['pen', 150]]);
export function totalCents(lines: Line[]) {
  if (!Array.isArray(lines) || !lines.length) throw new Error('Order needs items');
  return lines.reduce((total, line) => {
    if (!line || !Number.isSafeInteger(line.quantity) || line.quantity < 1) throw new Error('Invalid quantity');
    const price = prices.get(line.sku);
    if (price === undefined) throw new Error('Unknown product');
    const value = total + price * line.quantity;
    if (!Number.isSafeInteger(value)) throw new Error('Total overflow');
    return value;
  }, 0);
}
