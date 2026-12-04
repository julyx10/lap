import { describe, expect, it } from 'vitest';
import { computeMontageLayout } from '@/features/montage/lib/montageLayout';
import { createTileLayerGroup, getGlobalMapTheme, getMapTheme, getMapThemes } from '@/features/map/mapProviders';

describe('montage layout', () => {
  const photos = [
    { fileId: 1, ratio: 1.5 },
    { fileId: 2, ratio: 0.75 },
    { fileId: 3, ratio: 1 },
  ];
  const style = { spacing: 0.02, border: 0.02, rotation: 5 };

  it('returns no layout for empty input or invalid ratio', () => {
    expect(computeMontageLayout([], 1.5, 'grid', style, 1)).toEqual([]);
    expect(computeMontageLayout(photos, 0, 'grid', style, 1)).toEqual([]);
  });

  it.each(['card', 'grid', 'mosaic', 'masonry', 'pile'] as const)('keeps %s items inside the page', (mode) => {
    const items = computeMontageLayout(photos, 1.5, mode, style, 42);
    expect(items).toHaveLength(photos.length);
    for (const item of items) {
      expect(item.fileId).toBeGreaterThan(0);
      expect(item.x).toBeGreaterThanOrEqual(0);
      expect(item.y).toBeGreaterThanOrEqual(0);
      expect(item.x + item.w).toBeLessThanOrEqual(1.0001);
      expect(item.y + item.h).toBeLessThanOrEqual(1.0001);
    }
  });

  it('is deterministic for pile layouts with the same seed', () => {
    const a = computeMontageLayout(photos, 1.5, 'pile', style, 7);
    const b = computeMontageLayout(photos, 1.5, 'pile', style, 7);
    expect(a).toEqual(b);
  });
});

describe('map providers', () => {
  it('returns global themes without a tianditu token', () => {
    expect(getMapThemes('global', '')).toHaveLength(2);
    expect(getMapThemes('tianditu', '')).toHaveLength(2);
    expect(getGlobalMapTheme(1).layers[0].attribution).toContain('Esri');
    expect(getGlobalMapTheme(0).layers[0].attribution).toContain('OpenStreetMap');
  });

  it('builds tianditu layer urls with encoded token', () => {
    const themes = getMapThemes('tianditu', 'a b');
    expect(themes[0].layers).toHaveLength(2);
    expect(themes[0].layers[0].url).toContain('tk=a%20b');
    expect(getMapTheme('tianditu', 'token', 1).layers[0].url).toContain('img_w');
  });

  it('creates single and grouped Leaflet layers', () => {
    const L = {
      tileLayer: (url: string) => ({ url }),
      layerGroup: (layers: any[]) => ({ layers }),
    };
    const single = createTileLayerGroup(L, { maxZoom: 19, layers: [{ url: 'a' }] });
    expect(single.layer).toEqual({ url: 'a' });
    const grouped = createTileLayerGroup(L, { maxZoom: 19, layers: [{ url: 'a' }, { url: 'b' }] });
    expect(grouped.tileLayers).toHaveLength(2);
    expect(grouped.layer).toEqual({ layers: [{ url: 'a' }, { url: 'b' }] });
  });
});
