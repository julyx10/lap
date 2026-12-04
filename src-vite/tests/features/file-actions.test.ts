import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import {
  buildDeleteRetryTargets,
  buildFileDeleteTargets,
  copyFilesToClipboard,
  countDeleteTargets,
  countRawPairTargets,
  countSingleTargets,
  dispatchFileAction,
  getClipboardFilePaths,
  getMediaKind,
  isOriginalUnavailableActionError,
  rawPairCompanionFormat,
  renameSingleFile,
  resolveExternalAppTarget,
  revealFile,
  shouldConfirmDelete,
} from '@/features/file-actions/lib/fileActions';
import {
  getAlbumAccessibility,
  getUnavailableAlbumIds,
  isFolderUnavailable,
  isOriginalStorageUnavailable,
  isOriginalUnavailable,
  requiresLocalContent,
  requiresOriginalAction,
  resetFileAccessibility,
  setAlbumAccessibility,
  setFileAccessibility,
  setFolderAccessibility,
} from '@/features/file-actions/lib/availability';

vi.mock('@/shared/api', () => ({
  checkFileAccessibility: vi.fn(async (path: string) => path !== '/offline.jpg'),
  copyImages: vi.fn(async (paths: string[]) => paths.length),
  renameFile: vi.fn(async (id: number, path: string, name: string) => `${path}#${id}#${name}`),
  revealPath: vi.fn(),
}));

const file = (overrides: Record<string, unknown> = {}) => ({
  id: 1,
  name: 'photo.jpg',
  file_path: '/photo.jpg',
  file_type: 1,
  ...overrides,
});

describe('file actions', () => {
  beforeEach(() => setActivePinia(createPinia()));
  it('dispatches rating/culling/external handlers and handlers map', () => {
    const hooks = {
      run: vi.fn((handler: () => void) => handler()),
      onRating: vi.fn(),
      onCulling: vi.fn(),
      onExternalApp: vi.fn(),
      onManageExternalApps: vi.fn(),
    };
    const handler = vi.fn();
    expect(dispatchFileAction('rating-3', {}, hooks)).toBe(true);
    expect(hooks.onRating).toHaveBeenCalledWith(3);
    expect(dispatchFileAction('culling-reject', {}, hooks)).toBe(true);
    expect(hooks.onCulling).toHaveBeenCalledWith(2);
    expect(dispatchFileAction('open-external-app:a', {}, hooks)).toBe(true);
    expect(hooks.onExternalApp).toHaveBeenCalledWith('a');
    expect(dispatchFileAction('manage-external-apps', {}, hooks)).toBe(true);
    expect(dispatchFileAction('copy', { copy: handler }, hooks)).toBe(true);
    expect(handler).toHaveBeenCalledOnce();
    expect(dispatchFileAction('missing', {}, hooks)).toBe(false);
  });

  it('classifies media kinds', () => {
    expect(getMediaKind([])).toBe('empty');
    expect(getMediaKind([{ file_type: 1 }])).toBe('image');
    expect(getMediaKind([{ file_type: 3 }])).toBe('image');
    expect(getMediaKind([{ file_type: 2 }])).toBe('video');
    expect(getMediaKind([{ file_type: 1 }, { file_type: 2 }])).toBe('mixed');
  });

  it('resolves external app targets', () => {
    const lookup = {
      externalAppsFor: (kind: string) => (kind === 'image' ? [{ id: 'app', path: '/app' }] : []),
      defaultExternalApp: (kind: string) => (kind === 'image' ? { path: '/default' } : null),
    };
    expect(resolveExternalAppTarget([], undefined, lookup)).toEqual({ kind: 'empty' });
    expect(resolveExternalAppTarget([file()], undefined, lookup)).toMatchObject({ kind: 'image', appPath: '/default' });
    expect(resolveExternalAppTarget([file()], 'app', lookup)).toMatchObject({ kind: 'image', appPath: '/app' });
    expect(resolveExternalAppTarget([file({ file_path: '' })], undefined, lookup)).toEqual({ kind: 'no-files' });
  });

  it('deduplicates clipboard paths and respects limit', () => {
    const pair = { file_path: '/raw.dng', live_photo_video_path: '/video.mov', media_subtype: 'raw_jpeg_pair' };
    expect(getClipboardFilePaths([pair], true)).toEqual({ paths: ['/raw.dng', '/video.mov'], filesOnly: true });
    expect(getClipboardFilePaths([file(), file({ file_path: '/b.jpg' })], false, 1)).toEqual({
      paths: ['/photo.jpg'],
      filesOnly: false,
    });
  });

  it('copies files with offline and accessibility handling', async () => {
    expect((await copyFilesToClipboard([], { groupRawJpegPairs: false })).cancelled).toBe(true);
    const ok = await copyFilesToClipboard([file()], { groupRawJpegPairs: false });
    expect(ok).toMatchObject({ copiedCount: 1, pathCount: 1, offline: false, cancelled: false });
    const offline = await copyFilesToClipboard([file({ file_path: '/offline.jpg' })], { groupRawJpegPairs: false });
    expect(offline.offline).toBe(true);
  });

  it('renames only changed files and reveals valid paths', async () => {
    expect(await renameSingleFile(file(), 'photo', 'jpg')).toMatchObject({ unchanged: true });
    expect(await renameSingleFile(file(), 'renamed', 'jpg')).toMatchObject({
      fileName: 'renamed.jpg',
      filePath: '/photo.jpg#1#renamed.jpg',
      unchanged: false,
    });
    expect(revealFile(null)).toBe(false);
    expect(revealFile(file())).toBe(true);
  });

  it('builds delete plans and counts paired targets', () => {
    const pair = file({
      id: 1,
      name: 'raw.dng',
      media_subtype: 'raw_jpeg_pair',
      live_photo_video_id: 2,
      live_photo_video_path: '/raw.jpg',
    });
    const single = file({ id: 3, name: 'single.jpg', file_path: '/single.jpg' });
    const targets = buildFileDeleteTargets([pair, single], true);
    expect(targets[0].rawPair).toBe(true);
    expect(targets[0].companion).toEqual({ id: 2, file_path: '/raw.jpg' });
    expect(targets[1].rawPair).toBe(false);
    const plan = { libraryId: 'lib', requestId: 1, files: targets };
    expect(shouldConfirmDelete(plan, false)).toBe(true);
    expect(shouldConfirmDelete({ libraryId: 'lib', requestId: 1, files: [targets[1]] }, false)).toBe(false);
    expect(countDeleteTargets(plan, 'both')).toBe(3);
    expect(countDeleteTargets(plan, 'raw')).toBe(2);
    expect(countRawPairTargets(plan)).toBe(1);
    expect(countSingleTargets(plan)).toBe(1);
    expect(rawPairCompanionFormat(plan)).toBe('JPEG');
    expect(buildDeleteRetryTargets(targets, [2])).toEqual([
      expect.objectContaining({ id: 2, file_path: '/raw.jpg', rawPair: false }),
    ]);
  });

  it('recognizes original unavailable errors', () => {
    expect(isOriginalUnavailableActionError('original_unavailable:x')).toBe(true);
    expect(isOriginalUnavailableActionError('other')).toBe(false);
  });
});

describe('availability', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetFileAccessibility();
  });

  it('tracks file/folder/album availability', () => {
    setAlbumAccessibility(1, false);
    expect(getAlbumAccessibility(1)).toBe(false);
    expect(getUnavailableAlbumIds()).toContain(1);
    setAlbumAccessibility(1, true);
    expect(getAlbumAccessibility(1)).toBe(true);
    setFileAccessibility('/a.jpg', false);
    expect(isOriginalUnavailable({ file_path: '/a.jpg' })).toBe(true);
    setFileAccessibility('/a.jpg', true);
    expect(isOriginalUnavailable({ file_path: '/a.jpg' })).toBe(false);
    setFolderAccessibility('/folder', false);
    expect(isFolderUnavailable('/folder')).toBe(true);
  });

  it('detects storage/action requirements', () => {
    expect(requiresOriginalAction('open')).toBe(false);
    expect(requiresOriginalAction('copy')).toBe(false);
    expect(requiresOriginalAction('reveal')).toBe(true);
    expect(requiresLocalContent('edit')).toBe(true);
    expect(requiresLocalContent('copy')).toBe(false);
  });
});
