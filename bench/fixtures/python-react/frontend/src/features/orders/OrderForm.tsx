import { useState, type FormEvent } from 'react';
import type { NewOrder, Product } from '../../api/types';
import { t, type Locale } from '../../i18n';
export function OrderForm({ products, locale, onSubmit }: { products: Product[]; locale: Locale; onSubmit: (order: NewOrder) => Promise<void> }) {
  const [customer, setCustomer] = useState('');
  const [sku, setSku] = useState('');
  const [quantity, setQuantity] = useState(1);
  const [busy, setBusy] = useState(false);
  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true);
    try { await onSubmit({ customer, lines: [{ sku: sku || products[0]?.sku, quantity }] }); }
    finally { setBusy(false); }
  }
  return <form onSubmit={submit}>
    <label>{t(locale, 'customer')}<input required value={customer} onChange={e => setCustomer(e.target.value)} /></label>
    <label>{t(locale, 'product')}<select value={sku || products[0]?.sku || ''} onChange={e => setSku(e.target.value)}>{products.map(p => <option key={p.sku} value={p.sku}>{p.name}</option>)}</select></label>
    <label>{t(locale, 'quantity')}<input type="number" min="1" step="1" required value={quantity} onChange={e => setQuantity(Number(e.target.value))} /></label>
    <button disabled={busy || !products.length}>{t(locale, 'submit')}</button>
  </form>;
}
