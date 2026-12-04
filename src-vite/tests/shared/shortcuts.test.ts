import { describe, expect, it } from 'vitest';
import {
  findShortcutMatches,
  getShortcut,
  matchesShortcut,
  type ShortcutContext,
  type ShortcutEventLike,
  type ShortcutPlatform,
} from '@/shared/lib/shortcuts';

const event = (overrides: Partial<ShortcutEventLike> = {}): ShortcutEventLike => ({
  key: '',
  code: '',
  repeat: false,
  altKey: false,
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  ...overrides,
});
const cmd = (key: string, code: string, extra: Partial<ShortcutEventLike> = {}) =>
  event({ key, code, metaKey: true, ...extra });

describe('shortcuts', () => {
  it('exposes known bindings', () => {
    expect(getShortcut('file.selectAll').defaultBindings.length).toBeGreaterThan(0);
    expect(getShortcut('file.trash')).toBeTruthy();
    expect(getShortcut('file.deletePermanently')).toBeTruthy();
  });
  it('matches platform fullscreen without stealing favorite', () => {
    for (const platform of ['mac', 'windows', 'linux'] as ShortcutPlatform[]) {
      const fullscreen = platform === 'mac' ? cmd('f', 'KeyF', { ctrlKey: true }) : event({ key: 'F11' });
      for (const context of ['content', 'image-viewer'] as ShortcutContext[]) {
        expect(findShortcutMatches(context, fullscreen, platform)).toContain('view.toggleFullscreen');
        expect(findShortcutMatches(context, event({ key: 'f', code: 'KeyF' }), platform)).toContain('meta.favorite');
      }
    }
  });
  it('distinguishes trash from permanent delete', () => {
    for (const platform of ['mac', 'windows', 'linux'] as ShortcutPlatform[]) {
      const trash = event({ key: 'Delete' });
      const permanent =
        platform === 'mac' ? cmd('Backspace', 'Backspace', { altKey: true }) : event({ key: 'Delete', shiftKey: true });
      expect(matchesShortcut('file.trash', trash, platform)).toBe(true);
      expect(matchesShortcut('file.deletePermanently', trash, platform)).toBe(false);
      expect(matchesShortcut('file.trash', permanent, platform)).toBe(false);
      expect(matchesShortcut('file.deletePermanently', permanent, platform)).toBe(true);
    }
  });
  it('follows layout characters and physical fallback', () => {
    expect(matchesShortcut('file.selectAll', cmd('a', 'KeyA'), 'mac')).toBe(true);
    expect(matchesShortcut('file.selectAll', cmd('q', 'KeyA'), 'mac')).toBe(false);
    expect(matchesShortcut('file.selectAll', cmd('a', 'KeyQ'), 'mac')).toBe(true);
    expect(matchesShortcut('file.selectAll', cmd('a', 'KeyS'), 'mac')).toBe(true);
    expect(matchesShortcut('file.copy', event({ key: 'с', code: 'KeyC', ctrlKey: true }), 'windows')).toBe(true);
    expect(matchesShortcut('file.selectAll', event({ key: 'ф', code: 'KeyA', metaKey: true }), 'mac')).toBe(true);
    expect(matchesShortcut('meta.rotateCounterclockwise', event({ key: 'R', code: 'KeyR', shiftKey: true }))).toBe(
      true,
    );
    expect(matchesShortcut('meta.culling.pick', event({ key: 'P', code: 'KeyP', shiftKey: true }))).toBe(true);
    expect(matchesShortcut('meta.rating.one', event({ key: '!', code: 'Digit1', shiftKey: true }))).toBe(true);
    expect(matchesShortcut('app.preferences', cmd(',', 'Semicolon'), 'mac')).toBe(true);
    expect(matchesShortcut('app.preferences', cmd('m', 'Comma'), 'mac')).toBe(false);
  });
  it('requires modifiers for letter actions', () => {
    expect(matchesShortcut('file.selectAll', event({ key: 'a', code: 'KeyA' }), 'mac')).toBe(false);
  });
});
