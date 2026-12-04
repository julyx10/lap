import { describe, expect, it } from 'vitest';
import { BUILTIN_THEMES, themeToCss, type CustomTheme } from '@/shared/lib/themes';

const theme: CustomTheme = {
  schema: 1,
  id: 'my-theme',
  name: 'My theme',
  appearance: 'dark',
  builtin: false,
  colors: {
    '--color-primary': '#ff0000',
    '--color-invalid': '#000000',
  },
  shape: { '--rounded-box': '0.5rem' },
};

describe('custom themes', () => {
  it('lists both builtin appearances', () => {
    expect(BUILTIN_THEMES.some((theme) => theme.appearance === 'light')).toBe(true);
    expect(BUILTIN_THEMES.some((theme) => theme.appearance === 'dark')).toBe(true);
  });

  it('serializes only allowed tokens', () => {
    const css = themeToCss(theme);
    expect(css).toContain('[data-theme="my-theme"]');
    expect(css).toContain('--color-primary:#ff0000;');
    expect(css).toContain('--radius-box:0.5rem;');
    expect(css).not.toContain('--color-invalid');
  });
});
