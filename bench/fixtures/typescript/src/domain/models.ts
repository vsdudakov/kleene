export interface Line { sku: string; quantity: number }
export interface NewOrder { customer: string; lines: Line[] }
export interface Order { id: number; customer: string; total_cents: number }
