import en from '@/locales/en.json';

/** The English message file defines the canonical shape of every locale. */
export type LocaleMessages = typeof en;

export function getLocaleMessages(
  messages: Record<string, unknown>,
  locale: string,
): LocaleMessages {
  return (messages[locale] ?? en) as LocaleMessages;
}
