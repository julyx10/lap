import { describe, expect, it } from 'vitest';
import {
  buildFolderBreadcrumbs,
  combineFileName,
  extractFileName,
  formatCameraInfo,
  formatCaptureSettingValue,
  formatDimensionText,
  formatDuration,
  formatFileSize,
  formatFolderBreadcrumb,
  formatGpsCoordinates,
  formatVideoDurationBadge,
  getFolderName,
  getFolderPath,
  getFullPath,
  getMediaItemSize,
  getRelativePath,
  getSelectOptions,
  isValidFileName,
  normalizePathForCompare,
  separator,
  shortenFilename,
  isWithinRootPath,
} from '@/shared/lib/utils';

describe('shared utils', () => {
  it('maps option labels to numeric values', () => {
    expect(getSelectOptions(['Name', 'Date'])).toEqual([
      { label: 'Name', value: 0 },
      { label: 'Date', value: 1 },
    ]);
  });
  it('formats media and file size', () => {
    expect(getMediaItemSize({ size: 10, companion_size: 5 })).toBe(15);
    expect(getMediaItemSize(null)).toBe(0);
    expect(formatFileSize(0)).toBe('0 KB');
    expect(formatFileSize(1024)).toBe('1 KB');
    expect(formatFileSize(1024 * 1024)).toBe('1.00 MB');
  });
  it('formats duration badges only for videos', () => {
    expect(formatDuration(65)).toBe('1:05');
    expect(formatDuration(3661)).toBe('1:01:01');
    expect(formatVideoDurationBadge({ file_type: 2, duration: 65 })).toBe('1:05');
    expect(formatVideoDurationBadge({ file_type: 1, duration: 65 })).toBe('');
    expect(formatVideoDurationBadge(null)).toBe('');
  });
  it('formats dimensions with ratio and megapixels', () => {
    expect(formatDimensionText(1920, 1080, true)).toContain('1920 × 1080');
    expect(formatDimensionText(1920, 1080, true)).toContain('16:9');
    expect(formatDimensionText(4000, 3000, false)).toContain('(12.0 MP)');
    expect(formatDimensionText(0, 10)).toBe('');
  });
  it('formats GPS and rejects invalid input', () => {
    expect(formatGpsCoordinates(1.5, -2.5)).toBe('1°30′00.00″ N, 2°30′00.00″ W');
    expect(formatGpsCoordinates('', 1)).toBe('');
    expect(formatGpsCoordinates(91, 0)).toBe('');
    expect(formatGpsCoordinates(null, null)).toBe('');
  });
  it('formats camera and capture values', () => {
    expect(formatCameraInfo('Canon', 'Canon EOS R5')).toBe('Canon EOS R5');
    expect(formatCameraInfo('Canon', 'EOS R5')).toBe('Canon EOS R5');
    expect(formatCameraInfo('', 'EOS R5')).toBe('EOS R5');
    expect(formatCameraInfo('', '')).toBe('');
    expect(formatCaptureSettingValue('1/250s f/2.80 ISO 100.00')).toBe('1/250s f/2.8 ISO 100');
  });
  it('builds folder paths and breadcrumbs', () => {
    const path = `${separator}library${separator}album${separator}day1`;
    const root = `${separator}library${separator}album`;
    expect(getFolderName(path)).toBe('day1');
    expect(getFolderPath(path)).toBe(root);
    expect(getFullPath(root, 'day1')).toBe(path);
    expect(getRelativePath(path, root)).toBe('day1');
    expect(normalizePathForCompare(path + separator)).toBe(path);
    expect(isWithinRootPath(path, root)).toBe(true);
    expect(isWithinRootPath(root, path)).toBe(false);
    expect(buildFolderBreadcrumbs(path, root, 'Album')).toEqual([
      { label: 'Album', path: root },
      { label: 'day1', path },
    ]);
    expect(formatFolderBreadcrumb(path, root, 'Album')).toBe('Album > day1');
  });
  it('handles filenames', () => {
    expect(extractFileName('photo.jpg')).toEqual({ name: 'photo', ext: 'jpg' });
    expect(extractFileName('README')).toEqual({ name: 'README', ext: '' });
    expect(combineFileName('photo', 'jpg')).toBe('photo.jpg');
    expect(combineFileName('photo', '')).toBe('photo');
    expect(shortenFilename('short.jpg')).toBe('short.jpg');
    expect(shortenFilename('a-very-long-photo-name.jpg', 12)).toContain('…');
    expect(shortenFilename('a-very-long-photo-name.jpg', 12)).toContain('.jpg');
    expect(isValidFileName('photo.jpg')).toBe(true);
    expect(isValidFileName('bad/name')).toBe(false);
  });
});
