import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';

const source = fs.readFileSync(new URL('../src/common/themes.ts', import.meta.url), 'utf8');
const code = ts.transpile(source.replace(/export /g, ''), { target: ts.ScriptTarget.ES2022 });
const api = new Function(`${code}; return {
  BUILTIN_THEMES, LIGHT_THEME_IDS, DARK_THEME_IDS, THEME_COLOR_TOKENS,
  sanitizeThemeColors, sanitizeThemeOverrides, themeOverrideToCss, findTheme,
  colorToHex, deriveBaseSurfaces, contrastRatio, isReadablePair, isValidColorValue, pickReadableTextColor
};`)();

const coreDefaults = {
  '--color-primary': '#38bdf8',
  '--color-base-100': '#1d232a',
  '--color-base-content': '#e5e7eb',
};

test('built-in theme IDs are unique and appearance-scoped', () => {
  const ids = api.BUILTIN_THEMES.map(theme => theme.id);
  assert.equal(new Set(ids).size, ids.length);
  assert.equal(ids.length, api.LIGHT_THEME_IDS.length + api.DARK_THEME_IDS.length);
  assert.ok(api.BUILTIN_THEMES.every(theme => theme.nameKey.startsWith('settings.general.theme_names.')));
});

test('theme editor exposes the 3 readable core tokens with primary first', () => {
  assert.deepEqual(
    api.THEME_COLOR_TOKENS.map(([token]) => token),
    [
      '--color-primary',
      '--color-base-100',
      '--color-base-content',
    ],
  );
  const localesDir = new URL('../src/locales/', import.meta.url);
  for (const file of fs.readdirSync(localesDir).filter(f => f.endsWith('.json'))) {
    const data = JSON.parse(fs.readFileSync(new URL(file, localesDir), 'utf8'));
    const colors = data.settings?.general?.theme_colors;
    for (const key of ['primary', 'background', 'text']) {
      assert.equal(typeof colors?.[key], 'string', `${file}: missing theme_colors.${key}`);
      assert.ok(colors[key].length > 0, `${file}: empty theme_colors.${key}`);
    }
  }
});

test('deriveBaseSurfaces derives harmonious base-200 and base-300 for light, dark, black, and CSS colors', () => {
  assert.deepEqual(api.deriveBaseSurfaces('#ffffff'), { base200: '#f2f2f2', base300: '#e6e6e6' });
  assert.deepEqual(api.deriveBaseSurfaces('#1d232a'), { base200: '#191e24', base300: '#151a1f' });
  const black = api.deriveBaseSurfaces('#000000');
  assert.notEqual(black.base200, '#000000');
  assert.notEqual(black.base300, black.base200);
  const oklch = api.deriveBaseSurfaces('oklch(0.3 0.02 250)');
  assert.match(oklch.base200, /^color-mix\(/);
  assert.match(oklch.base300, /^color-mix\(/);
});

test('theme overrides validate built-in IDs, colors, legacy arrays, and reject CSS injection', () => {
  const valid = api.sanitizeThemeOverrides({
    dark: { '--color-primary': '#38bdf8', '--color-accent': '#ff00ff' },
    'custom-legacy': { '--color-primary': '#123456' },
    nord: { '--color-primary': 'red;}body{display:none' },
  });
  assert.deepEqual(valid, { dark: { '--color-primary': '#38bdf8' } });
  assert.deepEqual(api.sanitizeThemeOverrides([]), {});
  assert.deepEqual(api.sanitizeThemeOverrides(null), {});
  assert.equal(api.sanitizeThemeColors({ '--color-primary': 'red;}body{display:none' }), null);
});

test('theme overrides serialize whitelisted variables and derive primary-content and base-200/300', () => {
  assert.equal(
    api.themeOverrideToCss('dark', { '--color-primary': '#38bdf8', '--color-accent': '#ff00ff' }),
    '[data-theme="dark"]{--color-primary:#38bdf8;--color-primary-content:#111827;}',
  );
  assert.equal(
    api.themeOverrideToCss('dark', { '--color-primary': '#1e3a8a' }),
    '[data-theme="dark"]{--color-primary:#1e3a8a;--color-primary-content:#ffffff;}',
  );
  assert.equal(
    api.themeOverrideToCss('dark', { '--color-base-100': '#1d232a' }),
    '[data-theme="dark"]{--color-base-100:#1d232a;--color-base-200:#191e24;--color-base-300:#151a1f;}',
  );
  assert.equal(api.themeOverrideToCss('custom-bad', { '--color-primary': '#38bdf8' }), '');
});

test('theme lookup falls back to the appearance default for unknown or legacy custom IDs', () => {
  assert.equal(api.findTheme('nord', 'light').id, 'nord');
  assert.equal(api.findTheme('dracula', 'dark').id, 'dracula');
  assert.equal(api.findTheme('custom-ocean', 'light').id, 'light');
  assert.equal(api.findTheme('custom-ocean', 'dark').id, 'dark');
  assert.equal(api.findTheme('missing', 'dark').id, 'dark');
});

test('contrast helpers detect unreadable pairs and pick readable text colors', () => {
  assert.ok(api.contrastRatio('#ffffff', '#000000') > 20);
  assert.equal(api.contrastRatio('#222222', '#222222'), 1);
  assert.equal(api.isReadablePair('#ffffff', '#111827'), true);
  assert.equal(api.isReadablePair('#222222', '#2a2a2a'), false);
  assert.equal(api.pickReadableTextColor('#ffffff'), '#111827');
  assert.equal(api.pickReadableTextColor('#111827'), '#ffffff');
});

test('editor applies valid color edits immediately, auto-adapts paired text, blocks low contrast, and clears on restore', () => {
  const editor = fs.readFileSync(new URL('../src/components/ThemeEditorDialog.vue', import.meta.url), 'utf8');
  const script = editor.slice(editor.indexOf('const colors ='), editor.indexOf('</script>'));
  const updates = [];
  const instance = new Function(
    'props', 'ref', 'computed', 'THEME_COLOR_TOKENS',
    'colorToHex', 'isReadablePair', 'isValidColorValue', 'pickReadableTextColor', 'sanitizeThemeColors', 'emit',
    `${ts.transpile(script, { target: ts.ScriptTarget.ES2022 })}; return { colors, hasOverrides, isTokenInvalid, setColor, restoreDefaults };`,
  )(
    {
      title: 'Dark',
      defaults: coreDefaults,
      overrides: { '--color-primary': '#00aaff' },
    },
    value => ({ value }),
    fn => ({ get value() { return fn(); } }),
    api.THEME_COLOR_TOKENS,
    api.colorToHex,
    api.isReadablePair,
    api.isValidColorValue,
    api.pickReadableTextColor,
    api.sanitizeThemeColors,
    (event, value) => { if (event === 'update') updates.push(value); },
  );

  assert.equal(instance.hasOverrides.value, true);

  // Editing a color immediately emits only changed tokens.
  instance.setColor('--color-primary', '#ff5500');
  assert.equal(instance.isTokenInvalid('--color-primary'), false);
  assert.deepEqual(updates.at(-1), { '--color-primary': '#ff5500' });

  // Dragging background to light automatically switches text to dark so contrast stays readable.
  instance.setColor('--color-base-100', '#ffffff');
  assert.equal(instance.colors.value['--color-base-content'], '#111827');
  assert.equal(instance.isTokenInvalid('--color-base-100'), false);
  assert.equal(instance.isTokenInvalid('--color-base-content'), false);

  // Setting text too close to background marks the pair invalid and does NOT emit an update.
  const countBeforeLowContrast = updates.length;
  instance.setColor('--color-base-content', '#f5f5f5');
  assert.equal(instance.isTokenInvalid('--color-base-content'), true);
  assert.equal(instance.isTokenInvalid('--color-base-100'), true);
  assert.equal(updates.length, countBeforeLowContrast);

  // Invalid CSS value does not emit an update.
  instance.setColor('--color-primary', 'not a color;');
  assert.equal(instance.isTokenInvalid('--color-primary'), true);
  assert.equal(updates.length, countBeforeLowContrast);

  // Restoring defaults resets values, clears hasOverrides, and immediately emits null.
  instance.restoreDefaults();
  assert.equal(instance.hasOverrides.value, false);
  assert.deepEqual(instance.colors.value, coreDefaults);
  assert.equal(updates.at(-1), null);
});
