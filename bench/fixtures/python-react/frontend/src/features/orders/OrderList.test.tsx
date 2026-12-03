import { expect, test } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { OrderList } from './OrderList';
test('renders localized empty state', () => {
  expect(renderToStaticMarkup(<OrderList orders={[]} locale="ru" />)).toContain('Заказов пока нет');
});
test('renders customer safely and converts cents', () => {
  const html = renderToStaticMarkup(<OrderList orders={[{ id: 1, customer: '<script>', total_cents: 2400 }]} locale="en" />);
  expect(html).toContain('&lt;script&gt;'); expect(html).toContain('$24.00');
});
