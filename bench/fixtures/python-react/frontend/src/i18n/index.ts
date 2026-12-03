import en from './en.json';
import ru from './ru.json';
export type Locale = 'en' | 'ru';
export type Label = keyof typeof en;
export const t = (locale: Locale, key: Label): string => ({ en, ru }[locale][key]);
