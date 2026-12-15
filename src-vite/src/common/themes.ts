export type ThemeAppearance = 'light' | 'dark';

export const LIGHT_THEME_IDS = [
  'light', 'cupcake', 'bumblebee', 'emerald', 'corporate', 'retro',
  'cyberpunk', 'valentine', 'garden', 'lofi', 'pastel', 'fantasy',
  'wireframe', 'cmyk', 'autumn', 'acid', 'lemonade', 'winter',
  'nord', 'caramellatte', 'silk',
] as const;

export const DARK_THEME_IDS = [
  'dark', 'synthwave', 'halloween', 'forest', 'aqua', 'black',
  'luxury', 'dracula', 'business', 'night', 'coffee', 'dim',
  'sunset', 'abyss',
] as const;

export interface BuiltinTheme {
  id: string;
  appearance: ThemeAppearance;
  nameKey: string;
  fallbackName: string;
}

export type ThemeColors = Record<string, string>;
export type ThemeOverrides = Record<string, ThemeColors>;

const toBuiltinTheme = (appearance: ThemeAppearance) => (id: string): BuiltinTheme => ({
  id,
  appearance,
  nameKey: `settings.general.theme_names.${id}`,
  fallbackName: id === 'light' || id === 'dark' ? 'Default' : id[0].toUpperCase() + id.slice(1),
});

export const BUILTIN_THEMES: BuiltinTheme[] = [
  ...LIGHT_THEME_IDS.map(toBuiltinTheme('light')),
  ...DARK_THEME_IDS.map(toBuiltinTheme('dark')),
];

const BUILTIN_THEME_IDS = new Set<string>(BUILTIN_THEMES.map(theme => theme.id));

// Core interface tokens shown in the theme editor.
// Primary content is derived from Accent; Base 200/300 are derived from Background.
export const THEME_COLOR_TOKENS = [
  ['--color-primary', 'settings.general.theme_colors.primary', 'Accent'],
  ['--color-base-100', 'settings.general.theme_colors.background', 'Background'],
  ['--color-base-content', 'settings.general.theme_colors.text', 'Text'],
] as const;

const ALLOWED_COLOR_TOKENS = new Set<string>(THEME_COLOR_TOKENS.map(([token]) => token));
const SAFE_CSS_VALUE = /^(?:#[0-9a-f]{3,8}|(?:rgb|hsl|oklch|oklab|lab|lch|color)\([^;{}<>]*\)|[a-z]+)$/i;

export const MIN_THEME_CONTRAST = 2.5;

export function isBuiltinThemeId(id: unknown): id is string {
  return typeof id === 'string' && BUILTIN_THEME_IDS.has(id);
}

export function isValidColorValue(value: unknown): value is string {
  if (typeof value !== 'string') return false;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 160 || !SAFE_CSS_VALUE.test(trimmed)) return false;
  return typeof CSS === 'undefined' || typeof CSS.supports !== 'function' || CSS.supports('color', trimmed);
}

export function sanitizeThemeColors(input: unknown): ThemeColors | null {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return null;
  const source = input as Record<string, unknown>;
  const colors: ThemeColors = {};
  for (const [token] of THEME_COLOR_TOKENS) {
    const value = source[token];
    if (value === undefined) continue;
    if (!isValidColorValue(value)) return null;
    colors[token] = value.trim();
  }
  return Object.keys(colors).length > 0 ? colors : null;
}

export function sanitizeThemeOverrides(input: unknown): ThemeOverrides {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return {};
  const overrides: ThemeOverrides = {};
  for (const [id, raw] of Object.entries(input as Record<string, unknown>)) {
    if (!isBuiltinThemeId(id)) continue;
    const colors = sanitizeThemeColors(raw);
    if (colors) overrides[id] = colors;
  }
  return overrides;
}

function parseHexRgb(hex: string): [number, number, number] | null {
  const match = hex.trim().match(/^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i);
  if (!match) return null;
  return [parseInt(match[1], 16), parseInt(match[2], 16), parseInt(match[3], 16)];
}

function relativeLuminance([r, g, b]: [number, number, number]): number {
  const channel = (v: number) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

export function contrastRatio(colorA: string, colorB: string): number | null {
  const hexA = colorToHex(colorA);
  const hexB = colorToHex(colorB);
  const rgbA = hexA ? parseHexRgb(hexA) : null;
  const rgbB = hexB ? parseHexRgb(hexB) : null;
  if (!rgbA || !rgbB) return null;
  const l1 = relativeLuminance(rgbA);
  const l2 = relativeLuminance(rgbB);
  const [light, dark] = l1 >= l2 ? [l1, l2] : [l2, l1];
  return (light + 0.05) / (dark + 0.05);
}

export function isReadablePair(colorA?: string, colorB?: string, min = MIN_THEME_CONTRAST): boolean {
  if (!colorA || !colorB) return true;
  const ratio = contrastRatio(colorA, colorB);
  return ratio === null || ratio >= min;
}

export function pickReadableTextColor(background: string): string {
  const light = contrastRatio(background, '#ffffff') ?? 0;
  const dark = contrastRatio(background, '#111827') ?? 0;
  return light >= dark ? '#ffffff' : '#111827';
}

function mixHex(a: [number, number, number], b: [number, number, number], amount: number): string {
  const blend = (from: number, to: number) => Math.round(from + (to - from) * amount);
  return '#' + [blend(a[0], b[0]), blend(a[1], b[1]), blend(a[2], b[2])]
    .map(n => Math.max(0, Math.min(255, n)).toString(16).padStart(2, '0'))
    .join('');
}

export function deriveBaseSurfaces(base100: string): { base200: string; base300: string } {
  const hex = colorToHex(base100);
  const rgb = hex ? parseHexRgb(hex) : null;
  if (!rgb) {
    return {
      base200: `color-mix(in oklab, ${base100}, black 6%)`,
      base300: `color-mix(in oklab, ${base100}, black 12%)`,
    };
  }
  const luminance = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255;
  if (luminance < 0.06) {
    // Near-black surfaces lift slightly so panels and sidebars stay distinguishable.
    return {
      base200: mixHex(rgb, [255, 255, 255], 0.06),
      base300: mixHex(rgb, [255, 255, 255], 0.12),
    };
  }
  const [step200, step300] = luminance >= 0.5 ? [0.05, 0.10] : [0.14, 0.26];
  return {
    base200: mixHex(rgb, [0, 0, 0], step200),
    base300: mixHex(rgb, [0, 0, 0], step300),
  };
}

export function themeOverrideToCss(themeId: string, colors: ThemeColors): string {
  if (!isBuiltinThemeId(themeId)) return '';
  const entries = Object.entries(colors)
    .filter(([token, value]) => ALLOWED_COLOR_TOKENS.has(token) && isValidColorValue(value))
    .map(([token, value]) => [token, value.trim()] as [string, string]);
  const primary = entries.find(([token]) => token === '--color-primary')?.[1];
  if (primary) {
    entries.push(['--color-primary-content', pickReadableTextColor(primary)]);
  }
  const base100 = entries.find(([token]) => token === '--color-base-100')?.[1];
  if (base100) {
    const { base200, base300 } = deriveBaseSurfaces(base100);
    entries.push(['--color-base-200', base200], ['--color-base-300', base300]);
  }
  const vars = entries.map(([token, value]) => `${token}:${value};`).join('');
  return vars ? `[data-theme="${themeId}"]{${vars}}` : '';
}

export function findTheme(id: unknown, appearance: ThemeAppearance): BuiltinTheme {
  const builtin = BUILTIN_THEMES.find(theme => theme.appearance === appearance && theme.id === id);
  return builtin || (appearance === 'light' ? BUILTIN_THEMES[0] : BUILTIN_THEMES[LIGHT_THEME_IDS.length]);
}

export function applyTheme(theme: BuiltinTheme, colors?: ThemeColors | null): void {
  let style = document.getElementById('lap-custom-theme') as HTMLStyleElement | null;
  if (!style) {
    style = document.createElement('style');
    style.id = 'lap-custom-theme';
    document.head.appendChild(style);
  }

  const readable = !colors || isReadablePair(colors['--color-base-100'], colors['--color-base-content']);
  const css = colors && readable ? themeOverrideToCss(theme.id, colors) : '';
  // Install custom variables before switching data-theme, and remove them only
  // after switching to an unedited built-in theme, so the frame never renders unstyled.
  if (css) style.textContent = css;
  document.documentElement.setAttribute('data-theme', theme.id);
  document.documentElement.style.colorScheme = theme.appearance;
  if (!css) style.textContent = '';
}

let probeCtx: CanvasRenderingContext2D | null | undefined;

export function colorToHex(value: string): string | null {
  const trimmed = value.trim();
  if (/^#[0-9a-f]{6}$/i.test(trimmed)) return trimmed.toLowerCase();
  if (typeof document === 'undefined' || !isValidColorValue(trimmed)) return null;
  if (probeCtx === undefined) {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    probeCtx = canvas.getContext('2d');
  }
  if (!probeCtx) return null;
  probeCtx.fillStyle = '#000000';
  probeCtx.fillStyle = trimmed;
  probeCtx.fillRect(0, 0, 1, 1);
  const [r, g, b] = probeCtx.getImageData(0, 0, 1, 1).data;
  return '#' + [r, g, b].map(n => n.toString(16).padStart(2, '0')).join('');
}

export function readBuiltinThemeColors(): ThemeColors {
  const style = document.getElementById('lap-custom-theme') as HTMLStyleElement | null;
  const previous = style?.textContent ?? '';
  if (style) style.textContent = '';
  const computed = getComputedStyle(document.documentElement);
  const colors: ThemeColors = {};
  for (const [token] of THEME_COLOR_TOKENS) {
    colors[token] = colorToHex(computed.getPropertyValue(token).trim()) || '#000000';
  }
  if (style) style.textContent = previous;
  return colors;
}

export function themeLabel(theme: BuiltinTheme, t: (key: string, fallback: string) => string): string {
  return t(theme.nameKey, theme.fallbackName);
}
