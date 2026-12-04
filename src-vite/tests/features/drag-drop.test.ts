import { describe, expect, it, vi } from 'vitest';
import {
  fileUrlToPath,
  getDroppedDirectoryNames,
  getExternalDropKind,
  getExternalDropPaths,
  getExternalDropUris,
  getExternalFileDropPaths,
  getExternalHttpDropUrls,
  hasExternalDropIntent,
} from '@/shared/platform/externalDrop';
import { isReturningNativeFileDrag, isWindowDragEdge, MAX_NATIVE_DRAG_FILES } from '@/shared/platform/nativeDrag';

function dataTransfer(data: Record<string, string> = {}, files: any[] = [], items: any[] = []) {
  return {
    types: Object.keys(data),
    files,
    items,
    getData: (type: string) => data[type] || '',
  } as unknown as DataTransfer;
}

describe('external drop parsing', () => {
  it('reads, de-duplicates and filters uri lists', () => {
    const dt = dataTransfer({
      'text/uri-list': '# comment\r\nfile:///a.jpg\r\nhttps://example.com/x.jpg\r\n',
    });
    expect(getExternalDropUris(dt)).toEqual(['file:///a.jpg', 'https://example.com/x.jpg']);
    expect(getExternalHttpDropUrls(getExternalDropUris(dt))).toEqual(['https://example.com/x.jpg']);
    expect(getExternalFileDropPaths(getExternalDropUris(dt))).toEqual(['/a.jpg']);
  });

  it('converts file URLs and resolves Windows paths', () => {
    expect(fileUrlToPath('file:///Users/me/a%20b.jpg')).toBe('/Users/me/a b.jpg');
    expect(fileUrlToPath('file:///C:/photos/a.jpg')).toBe('C:/photos/a.jpg');
    expect(fileUrlToPath('file://server/share/a.jpg')).toBe('//server/share/a.jpg');
    expect(fileUrlToPath('https://example.com/a.jpg')).toBeNull();
  });

  it('detects drop intent and paths from files', () => {
    expect(hasExternalDropIntent(null)).toBe(false);
    expect(hasExternalDropIntent(dataTransfer({ 'text/uri-list': 'file:///a' }))).toBe(true);
    const dt = dataTransfer({}, [{ path: '/tmp/a.jpg' }], []);
    expect(getExternalDropPaths(dt)).toEqual(['/tmp/a.jpg']);
  });

  it('classifies files, directories, mixed and unknown entries', () => {
    const fileEntry = { isFile: true, isDirectory: false };
    const dirEntry = { isFile: false, isDirectory: true, name: 'folder' };
    expect(getExternalDropKind(dataTransfer({}, [], [{ webkitGetAsEntry: () => fileEntry }]))).toBe('files');
    expect(getExternalDropKind(dataTransfer({}, [], [{ webkitGetAsEntry: () => dirEntry }]))).toBe('folders');
    expect(getDroppedDirectoryNames(dataTransfer({}, [], [{ webkitGetAsEntry: () => dirEntry }]))).toEqual(['folder']);
    expect(
      getExternalDropKind(
        dataTransfer({}, [], [{ webkitGetAsEntry: () => fileEntry }, { webkitGetAsEntry: () => dirEntry }]),
      ),
    ).toBe('mixed');
    expect(getExternalDropKind(dataTransfer({}, [], [{ kind: 'file', type: '' }]))).toBe('unknown');
  });
});

describe('native drag helpers', () => {
  it('exposes the native drag limit', () => {
    expect(MAX_NATIVE_DRAG_FILES).toBe(1000);
  });

  it('detects window edges', () => {
    expect(isWindowDragEdge({ clientX: 5, clientY: 100 } as MouseEvent)).toBe(true);
    expect(isWindowDragEdge({ clientX: 100, clientY: 100 } as MouseEvent)).toBe(false);
  });

  it('tracks returning native drags by event type', () => {
    const dragenter = { type: 'dragenter' } as DragEvent;
    const drop = { type: 'drop' } as DragEvent;
    expect(isReturningNativeFileDrag(dragenter)).toBe(false);
    expect(isReturningNativeFileDrag(drop)).toBe(false);
  });
});
