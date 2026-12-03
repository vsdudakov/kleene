import { expect, test } from 'vitest';
import en from './en.json';
import ru from './ru.json';
test('Russian catalog covers every label', () => {
  expect(Object.keys(ru).sort()).toEqual(Object.keys(en).sort());
  for (const value of Object.values(ru)) expect(value).toMatch(/[А-Яа-яЁё]/);
});
