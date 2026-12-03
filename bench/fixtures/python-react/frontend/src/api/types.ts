export interface Product { sku: string; name: string; price_cents: number }
export interface Order { id: number; customer: string; total_cents: number }
export interface NewOrder { customer: string; lines: { sku: string; quantity: number }[] }
