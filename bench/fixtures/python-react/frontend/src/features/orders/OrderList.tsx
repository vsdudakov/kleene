import type { Order } from '../../api/types';
import { t, type Locale } from '../../i18n';
import { money } from './money';
export function OrderList({ orders, locale }: { orders: Order[]; locale: Locale }) {
  if (!orders.length) return <p>{t(locale, 'empty')}</p>;
  return <ul>{orders.map(order => <li key={order.id}>{order.customer} — {t(locale, 'total')}: {money(order.total_cents, locale)}</li>)}</ul>;
}
