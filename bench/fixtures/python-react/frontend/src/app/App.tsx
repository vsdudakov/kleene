import { useEffect, useState } from 'react';
import { api } from '../api/client';
import type { NewOrder, Order, Product } from '../api/types';
import { OrderForm } from '../features/orders/OrderForm';
import { OrderList } from '../features/orders/OrderList';
import { t, type Locale } from '../i18n';
export function App() {
  const [locale, setLocale] = useState<Locale>('en');
  const [products, setProducts] = useState<Product[]>([]);
  const [orders, setOrders] = useState<Order[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  useEffect(() => { let active = true;
    Promise.all([api.products(), api.orders()]).then(([p, o]) => { if (active) { setProducts(p); setOrders(o); } })
      .catch(() => { if (active) setError(true); }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, []);
  async function create(order: NewOrder) {
    setError(false);
    try { const created = await api.createOrder(order); setOrders(current => [created, ...current]); }
    catch { setError(true); }
  }
  return <main><select aria-label="Language" value={locale} onChange={e => setLocale(e.target.value as Locale)}><option value="en">English</option><option value="ru">Русский</option></select>
    <h1>{t(locale, 'title')}</h1>{loading && <p>{t(locale, 'loading')}</p>}{error && <p role="alert">{t(locale, 'error')}</p>}
    <OrderForm products={products} locale={locale} onSubmit={create} /><OrderList orders={orders} locale={locale} />
  </main>;
}
