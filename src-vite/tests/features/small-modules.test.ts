import { describe, expect, it } from 'vitest';
import {
  getAlbumQueueIndex,
  getAlbumScanIcon,
  getAlbumScanState,
  shouldAnimateAlbumScanIcon,
} from '@/features/albums/lib/scanStatus';
import { normalizeStatusBarFields } from '@/shared/lib/statusBarFields';
import { cardItemMetrics, thumbnailSpacing } from '@/shared/lib/thumbnailSpacing';
import {
  gridSizeFromPosition,
  gridSizePositionFromGridSize,
  normalizeGridSizePosition,
  normalizeThumbnailSize,
  thumbnailProfile,
} from '@/shared/lib/thumbnailProfiles';
import { shuffled } from '@/features/montage/lib/montageLayout';
import { getMatchingPaneFileInfo } from '@/features/file-info/lib/metadataSync';

describe('album scan status', () => {
  it('finds queue positions and derives state', () => {
    expect(getAlbumQueueIndex(2, ['1', 2, 3])).toBe(1);
    expect(getAlbumQueueIndex(0, [])).toBe(-1);
    expect(getAlbumScanState({ albumId: 1, albumQueue: [1, 2] })).toBe('scanning');
    expect(getAlbumScanState({ albumId: 2, albumQueue: [1, 2] })).toBe('queued');
    expect(getAlbumScanState({ albumId: 1, albumQueue: [1], status: 2 })).toBe('paused');
    expect(getAlbumScanState({ albumId: 9, albumQueue: [], pausedAlbumIds: [9] })).toBe('paused');
    expect(getAlbumScanState({ albumId: 9, albumQueue: [] })).toBe('complete');
    expect(getAlbumScanState({ albumId: 0, albumQueue: [] })).toBe('complete');
  });

  it('maps icons and animation', () => {
    expect(getAlbumScanIcon('scanning')).toBe('update');
    expect(getAlbumScanIcon('queued')).toBe('update');
    expect(getAlbumScanIcon('paused')).toBe('dot');
    expect(getAlbumScanIcon('complete')).toBe('none');
    expect(shouldAnimateAlbumScanIcon('scanning')).toBe(true);
    expect(shouldAnimateAlbumScanIcon('queued')).toBe(false);
  });
});

describe('status bar fields', () => {
  it('applies defaults and preserves known order', () => {
    const fields = normalizeStatusBarFields(null);
    expect(fields.find((field) => field.key === 'name')?.visible).toBe(true);
    expect(fields.find((field) => field.key === 'folder')?.visible).toBe(true);
    expect(fields.find((field) => field.key === 'dimension')?.visible).toBe(true);
    expect(fields.find((field) => field.key === 'camera')?.visible).toBe(false);
    expect(
      normalizeStatusBarFields([{ key: 'camera', visible: true }]).find((field) => field.key === 'camera')?.visible,
    ).toBe(true);
  });

  it('migrates legacy color fields and drops unknown keys', () => {
    const fields = normalizeStatusBarFields([
      { key: 'iccProfile', visible: false },
      { key: 'colorSpace', visible: true },
      { key: 'unknown', visible: true },
    ]);
    expect(fields.find((field) => field.key === 'colorInfo')?.visible).toBe(true);
    expect(fields.some((field) => field.key === 'unknown')).toBe(false);
  });
});

describe('thumbnail sizing', () => {
  it('snaps sizes and positions', () => {
    expect(normalizeThumbnailSize(256)).toBe(256);
    expect(normalizeThumbnailSize(1000)).toBe(512);
    expect(thumbnailProfile(1024).maxGridSize).toBe(720);
    expect(normalizeGridSizePosition(-1)).toBe(0);
    expect(normalizeGridSizePosition(2)).toBe(1);
    expect(gridSizeFromPosition(0, 512)).toBe(120);
    expect(gridSizeFromPosition(1, 512)).toBe(360);
    expect(gridSizePositionFromGridSize(240, 512)).toBeCloseTo(0.5);
  });

  it('computes spacing and card metrics', () => {
    expect(thumbnailSpacing(0, 1).pixels).toBe(0);
    expect(thumbnailSpacing(2, 1).pixels).toBe(20);
    expect(thumbnailSpacing(1, 2).pixels).toBe(16);
    const metrics = cardItemMetrics(1, true, true, 2);
    expect(metrics.labelHeight).toBe(52);
    expect(cardItemMetrics(1, false, false, 0).labelHeight).toBe(0);
  });
});

describe('montage shuffle', () => {
  it('returns a permutation and supports deterministic random', () => {
    const values = [1, 2, 3, 4, 5];
    const result = shuffled(values, () => 0.5);
    expect([...result].sort((a, b) => a - b)).toEqual(values);
    expect(values).toEqual([1, 2, 3, 4, 5]);
  });
});

describe('metadata sync helpers', () => {
  it('matches only the active file id', () => {
    expect(getMatchingPaneFileInfo({ id: '3', value: 1 }, 3)).toEqual({ id: '3', value: 1 });
    expect(getMatchingPaneFileInfo({ id: 4 }, 3)).toBeNull();
    expect(getMatchingPaneFileInfo(null, 3)).toBeNull();
    expect(getMatchingPaneFileInfo({ id: 3 }, 0)).toBeNull();
  });
});
