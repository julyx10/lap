import { describe, expect, it } from 'vitest';
import { i18n, initializeLanguage, loadLanguage, resolveSystemLanguage } from '@/app/i18n';

describe('app i18n', () => {
  it('resolves supported and unsupported system languages', () => {
    expect(resolveSystemLanguage('en-US')).toBe('en');
    expect(resolveSystemLanguage('zh-CN')).toBe('zh');
    expect(resolveSystemLanguage('zh-TW')).toBe('zh-TW');
    expect(resolveSystemLanguage('not-a-language')).toBe('en');
    expect(resolveSystemLanguage(null)).toBe('en');
  });

  it('loads languages once and exposes messages', async () => {
    await loadLanguage('en');
    await loadLanguage('en');
    expect(i18n.global.availableLocales).toContain('en');
    expect(i18n.global.getLocaleMessage('en')).toBeTruthy();
  });

  it('rejects unsupported language loading', async () => {
    await expect(loadLanguage('xx-unsupported')).rejects.toThrow(/Unsupported language/);
  });

  it('initializes to a supported language', async () => {
    const language = await initializeLanguage('zh');
    expect(['zh', 'en']).toContain(language);
    expect(i18n.global.locale.value).toBe(language);
  });
});
