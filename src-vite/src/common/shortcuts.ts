export type ShortcutPlatform = 'mac' | 'windows' | 'linux';

export type ShortcutContext =
  | 'global'
  | 'content'
  | 'media-viewer'
  | 'image-viewer'
  | 'settings'
  | 'album-list'
  | 'album-folder'
  | 'tag-dialog'
  | 'map';

export type ShortcutActionId =
  | 'app.sidebar.toggle'
  | 'app.scale.increase'
  | 'app.scale.decrease'
  | 'app.scale.reset'
  | 'app.preferences'
  | 'app.search'
  | 'file.openNewWindow'
  | 'file.openExternalApp'
  | 'file.editImage'
  | 'file.copy'
  | 'file.copyPath'
  | 'file.paste'
  | 'file.selectAll'
  | 'file.selectNone'
  | 'file.invertSelection'
  | 'file.rename'
  | 'file.moveTo'
  | 'file.trash'
  | 'file.deletePermanently'
  | 'file.reveal'
  | 'file.refreshInfo'
  | 'file.searchSimilar'
  | 'meta.favorite'
  | 'meta.rating.clear'
  | 'meta.rating.one'
  | 'meta.rating.two'
  | 'meta.rating.three'
  | 'meta.rating.four'
  | 'meta.rating.five'
  | 'meta.culling.pick'
  | 'meta.culling.reject'
  | 'meta.culling.unreviewed'
  | 'meta.tag'
  | 'meta.collection'
  | 'meta.quickCollection'
  | 'meta.edit'
  | 'meta.rotate'
  | 'meta.rotateCounterclockwise'
  | 'meta.info'
  | 'view.quickPreview'
  | 'view.togglePlayback'
  | 'view.seekBackward'
  | 'view.seekForward'
  | 'view.close'
  | 'view.next'
  | 'view.previous'
  | 'view.first'
  | 'view.last'
  | 'view.pageUp'
  | 'view.pageDown'
  | 'view.zoomIn'
  | 'view.zoomOut'
  | 'view.zoomInDirectional'
  | 'view.zoomOutDirectional'
  | 'view.zoomFit'
  | 'view.cycleRawPreview'
  | 'view.toggleAfAreas'
  | 'view.toggleFaces'
  | 'view.toggleFullscreen'
  | 'view.cycleBackground'
  | 'view.backgroundTheme'
  | 'view.backgroundBlack'
  | 'view.backgroundDarkGray'
  | 'view.backgroundMediumGray'
  | 'view.backgroundLightGray'
  | 'view.backgroundWhite'
  | 'view.togglePane';

export type ShortcutModifier = 'ctrl' | 'meta' | 'alt' | 'shift' | 'cmdOrCtrl';

type ShortcutLabel = string | Partial<Record<ShortcutPlatform, string>> & { default?: string };

export interface ShortcutBinding {
  key?: string;
  code?: string;
  modifiers?: readonly ShortcutModifier[];
  platforms?: readonly ShortcutPlatform[];
  allowShift?: boolean;
  label: ShortcutLabel;
}

export interface ShortcutDefinition {
  id: ShortcutActionId;
  contexts: readonly ShortcutContext[];
  defaultBindings: readonly ShortcutBinding[];
  readonly?: boolean;
}

export interface ShortcutEventLike {
  key: string;
  code?: string;
  altKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  shiftKey?: boolean;
}

export const VIEW_BACKGROUND_SHORTCUTS = [
  { actionId: 'view.backgroundTheme', value: 0 },
  { actionId: 'view.backgroundBlack', value: 1 },
  { actionId: 'view.backgroundDarkGray', value: 2 },
  { actionId: 'view.backgroundMediumGray', value: 3 },
  { actionId: 'view.backgroundLightGray', value: 4 },
  { actionId: 'view.backgroundWhite', value: 5 },
] as const satisfies ReadonlyArray<{ actionId: ShortcutActionId; value: number }>;

export const DEFAULT_PLATFORM: ShortcutPlatform = (() => {
  if (typeof navigator === 'undefined') return 'windows';
  const platform = `${navigator.platform || ''} ${navigator.userAgent || ''}`;
  if (/mac/i.test(platform)) return 'mac';
  if (/linux|x11/i.test(platform)) return 'linux';
  return 'windows';
})();

export const SHORTCUTS: readonly ShortcutDefinition[] = [
  {
    id: 'app.sidebar.toggle',
    contexts: ['global'],
    defaultBindings: [
      { code: 'KeyB', modifiers: ['cmdOrCtrl'], allowShift: true, label: { mac: '⌘B', windows: 'Ctrl+B', linux: 'Ctrl+B' } },
    ],
  },
  {
    id: 'app.scale.increase',
    contexts: ['global'],
    defaultBindings: [
      { key: '=', modifiers: ['cmdOrCtrl'], label: { mac: '⌘=', windows: 'Ctrl+=', linux: 'Ctrl+=' } },
      { key: '+', modifiers: ['cmdOrCtrl'], allowShift: true, label: { mac: '⌘+', windows: 'Ctrl++', linux: 'Ctrl++' } },
      { code: 'NumpadAdd', modifiers: ['cmdOrCtrl'], label: { mac: '⌘+', windows: 'Ctrl++', linux: 'Ctrl++' } },
    ],
  },
  {
    id: 'app.scale.decrease',
    contexts: ['global'],
    defaultBindings: [
      { key: '-', modifiers: ['cmdOrCtrl'], label: { mac: '⌘-', windows: 'Ctrl+-', linux: 'Ctrl+-' } },
      { key: '_', modifiers: ['cmdOrCtrl', 'shift'], label: { mac: '⌘-', windows: 'Ctrl+-', linux: 'Ctrl+-' } },
      { code: 'NumpadSubtract', modifiers: ['cmdOrCtrl'], label: { mac: '⌘-', windows: 'Ctrl+-', linux: 'Ctrl+-' } },
    ],
  },
  {
    id: 'app.scale.reset',
    contexts: ['global'],
    defaultBindings: [
      { key: '0', modifiers: ['cmdOrCtrl'], label: { mac: '⌘0', windows: 'Ctrl+0', linux: 'Ctrl+0' } },
      { code: 'Numpad0', modifiers: ['cmdOrCtrl'], label: { mac: '⌘0', windows: 'Ctrl+0', linux: 'Ctrl+0' } },
    ],
  },
  {
    id: 'app.preferences',
    contexts: ['global'],
    defaultBindings: [
      { code: 'Comma', modifiers: ['cmdOrCtrl'], label: { mac: '⌘,', windows: 'Ctrl+,', linux: 'Ctrl+,' } },
    ],
  },
  {
    id: 'app.search',
    contexts: ['global'],
    defaultBindings: [
      { code: 'Slash', modifiers: ['cmdOrCtrl'], allowShift: true, label: { mac: '⌘/', windows: 'Ctrl+/', linux: 'Ctrl+/' } },
    ],
  },
  {
    id: 'file.openNewWindow',
    contexts: ['content'],
    defaultBindings: [
      { key: 'Enter', modifiers: ['cmdOrCtrl'], allowShift: true, label: { mac: '⌘⏎', windows: 'Ctrl+Enter', linux: 'Ctrl+Enter' } },
    ],
  },
  {
    id: 'file.openExternalApp',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyE', modifiers: ['cmdOrCtrl', 'shift'], label: { mac: '⇧⌘E', windows: 'Ctrl+Shift+E', linux: 'Ctrl+Shift+E' } },
    ],
  },
  {
    id: 'file.editImage',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyE', modifiers: ['cmdOrCtrl'], label: { mac: '⌘E', windows: 'Ctrl+E', linux: 'Ctrl+E' } },
    ],
  },
  {
    id: 'file.copyPath',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [
      { code: 'KeyC', modifiers: ['meta', 'alt'], platforms: ['mac'], label: '⌥⌘C' },
      { code: 'KeyC', modifiers: ['ctrl', 'shift'], platforms: ['windows', 'linux'], label: 'Ctrl+Shift+C' },
    ],
  },
  {
    id: 'file.copy',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyC', modifiers: ['meta'], platforms: ['mac'], allowShift: true, label: '⌘C' },
      { code: 'KeyC', modifiers: ['ctrl'], platforms: ['windows', 'linux'], label: 'Ctrl+C' },
    ],
  },
  {
    id: 'file.paste',
    contexts: ['content', 'album-list', 'album-folder'],
    defaultBindings: [
      { code: 'KeyV', modifiers: ['cmdOrCtrl'], label: { mac: '⌘V', windows: 'Ctrl+V', linux: 'Ctrl+V' } },
    ],
  },
  {
    id: 'file.selectAll',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyA', modifiers: ['cmdOrCtrl'], label: { mac: '⌘A', windows: 'Ctrl+A', linux: 'Ctrl+A' } },
    ],
  },
  {
    id: 'file.selectNone',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyD', modifiers: ['cmdOrCtrl'], label: { mac: '⌘D', windows: 'Ctrl+D', linux: 'Ctrl+D' } },
    ],
  },
  {
    id: 'file.invertSelection',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyI', modifiers: ['cmdOrCtrl'], label: { mac: '⌘I', windows: 'Ctrl+I', linux: 'Ctrl+I' } },
    ],
  },
  {
    id: 'file.rename',
    contexts: ['content'],
    defaultBindings: [
      { key: 'Enter', platforms: ['mac'], allowShift: true, label: { mac: '⏎' } },
      { key: 'F2', platforms: ['windows', 'linux'], allowShift: true, label: { windows: 'F2', linux: 'F2' } },
    ],
  },
  {
    id: 'file.moveTo',
    contexts: ['content'],
    defaultBindings: [{ code: 'KeyM', modifiers: ['cmdOrCtrl', 'shift'], label: { mac: '⇧⌘M', windows: 'Ctrl+Shift+M', linux: 'Ctrl+Shift+M' } }],
  },
  {
    id: 'file.trash',
    contexts: ['content'],
    defaultBindings: [
      { key: 'Backspace', modifiers: ['meta'], platforms: ['mac'], label: { mac: '⌘⌫' } },
      { key: 'Delete', label: { mac: '⌦', windows: 'Del', linux: 'Del' } },
    ],
  },
  {
    id: 'file.deletePermanently',
    contexts: ['content'],
    defaultBindings: [
      { key: 'Backspace', modifiers: ['meta', 'alt'], platforms: ['mac'], label: { mac: '⌘⌥⌫' } },
      { key: 'Delete', modifiers: ['shift'], platforms: ['windows', 'linux'], label: { windows: 'Shift+Del', linux: 'Shift+Del' } },
    ],
  },
  {
    id: 'file.reveal',
    contexts: ['content'],
    defaultBindings: [
      { code: 'KeyR', modifiers: ['cmdOrCtrl'], label: { mac: '⌘R', windows: 'Ctrl+R', linux: 'Ctrl+R' } },
    ],
  },
  {
    id: 'file.refreshInfo',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [
      { code: 'KeyR', modifiers: ['cmdOrCtrl', 'shift'], label: { mac: '⇧⌘R', windows: 'Ctrl+Shift+R', linux: 'Ctrl+Shift+R' } },
    ],
  },
  {
    id: 'file.searchSimilar',
    contexts: ['content'],
    defaultBindings: [{ code: 'KeyS', allowShift: true, label: 'S' }],
  },
  {
    id: 'meta.favorite',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyF', allowShift: true, label: 'F' }],
  },
  {
    id: 'meta.rating.clear',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '0', label: '0' },
      { code: 'Digit0', modifiers: ['shift'], label: { mac: '⇧0', windows: 'Shift+0', linux: 'Shift+0' } },
    ],
  },
  {
    id: 'meta.rating.one',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '1', label: '1' },
      { code: 'Digit1', modifiers: ['shift'], label: { mac: '⇧1', windows: 'Shift+1', linux: 'Shift+1' } },
    ],
  },
  {
    id: 'meta.rating.two',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '2', label: '2' },
      { code: 'Digit2', modifiers: ['shift'], label: { mac: '⇧2', windows: 'Shift+2', linux: 'Shift+2' } },
    ],
  },
  {
    id: 'meta.rating.three',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '3', label: '3' },
      { code: 'Digit3', modifiers: ['shift'], label: { mac: '⇧3', windows: 'Shift+3', linux: 'Shift+3' } },
    ],
  },
  {
    id: 'meta.rating.four',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '4', label: '4' },
      { code: 'Digit4', modifiers: ['shift'], label: { mac: '⇧4', windows: 'Shift+4', linux: 'Shift+4' } },
    ],
  },
  {
    id: 'meta.rating.five',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { key: '5', label: '5' },
      { code: 'Digit5', modifiers: ['shift'], label: { mac: '⇧5', windows: 'Shift+5', linux: 'Shift+5' } },
    ],
  },
  {
    id: 'meta.culling.pick',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyP', allowShift: true, label: 'P' }],
  },
  {
    id: 'meta.culling.reject',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyX', allowShift: true, label: 'X' }],
  },
  {
    id: 'meta.culling.unreviewed',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyU', allowShift: true, label: 'U' }],
  },
  {
    id: 'meta.tag',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyT', allowShift: true, label: 'T' }],
  },
  {
    id: 'meta.collection',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyB', label: 'B' }],
  },
  {
    id: 'meta.quickCollection',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyQ', label: 'Q' }],
  },
  {
    id: 'meta.edit',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyM', label: 'M' }],
  },
  {
    id: 'meta.rotate',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyR', label: 'R' }],
  },
  {
    id: 'meta.rotateCounterclockwise',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyR', modifiers: ['shift'], label: { mac: '⇧R', windows: 'Shift+R', linux: 'Shift+R' } }],
  },
  {
    id: 'meta.info',
    contexts: ['content', 'media-viewer'],
    defaultBindings: [
      { code: 'KeyI', label: 'I' },
    ],
  },
  {
    id: 'view.quickPreview',
    contexts: ['content'],
    defaultBindings: [
      { key: 'Enter', platforms: ['windows', 'linux'], label: { windows: 'Enter', linux: 'Enter' } },
      { key: ' ', label: 'Space' },
      { key: 'Space', label: 'Space' },
    ],
  },
  {
    id: 'view.close',
    contexts: ['content', 'image-viewer', 'settings'],
    defaultBindings: [{ key: 'Escape', label: 'Esc' }],
  },
  {
    id: 'view.togglePlayback',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ key: ' ', label: 'Space' }, { key: 'Space', label: 'Space' }],
  },
  {
    id: 'view.seekBackward',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [{ key: 'ArrowLeft', modifiers: ['shift'], label: { mac: '⇧←', windows: 'Shift+←', linux: 'Shift+←' } }],
  },
  {
    id: 'view.seekForward',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [{ key: 'ArrowRight', modifiers: ['shift'], label: { mac: '⇧→', windows: 'Shift+→', linux: 'Shift+→' } }],
  },
  {
    id: 'view.next',
    contexts: ['content', 'image-viewer', 'album-list', 'album-folder'],
    defaultBindings: [{ key: 'ArrowRight', label: '→' }],
  },
  {
    id: 'view.previous',
    contexts: ['content', 'image-viewer', 'album-list', 'album-folder'],
    defaultBindings: [{ key: 'ArrowLeft', label: '←' }],
  },
  {
    id: 'view.first',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [
      { key: 'ArrowUp', modifiers: ['meta'], platforms: ['mac'], label: { mac: '⌘↑' } },
      { key: 'Home', platforms: ['windows', 'linux'], label: { windows: 'Home', linux: 'Home' } },
    ],
  },
  {
    id: 'view.last',
    contexts: ['content', 'image-viewer'],
    defaultBindings: [
      { key: 'ArrowDown', modifiers: ['meta'], platforms: ['mac'], label: { mac: '⌘↓' } },
      { key: 'End', platforms: ['windows', 'linux'], label: { windows: 'End', linux: 'End' } },
    ],
  },
  {
    id: 'view.pageUp',
    contexts: ['content'],
    defaultBindings: [{ key: 'PageUp', label: { mac: 'Fn↑', windows: 'PgUp', linux: 'PgUp' } }],
  },
  {
    id: 'view.pageDown',
    contexts: ['content'],
    defaultBindings: [{ key: 'PageDown', label: { mac: 'Fn↓', windows: 'PgDn', linux: 'PgDn' } }],
  },
  {
    id: 'view.zoomIn',
    contexts: ['content', 'media-viewer', 'image-viewer', 'map'],
    defaultBindings: [{ key: '=', label: '=' }],
  },
  {
    id: 'view.zoomOut',
    contexts: ['content', 'media-viewer', 'image-viewer', 'map'],
    defaultBindings: [{ key: '-', label: '-' }],
  },
  {
    id: 'view.zoomInDirectional',
    contexts: ['image-viewer'],
    defaultBindings: [{ key: 'ArrowUp', label: '↑' }],
  },
  {
    id: 'view.zoomOutDirectional',
    contexts: ['image-viewer'],
    defaultBindings: [{ key: 'ArrowDown', label: '↓' }],
  },
  {
    id: 'view.zoomFit',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyZ', label: 'Z' }],
  },
  {
    id: 'view.cycleRawPreview',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyR', modifiers: ['alt'], label: { mac: '⌥R', windows: 'Alt+R', linux: 'Alt+R' } }],
  },
  {
    id: 'view.toggleFullscreen',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { code: 'KeyF', modifiers: ['ctrl', 'meta'], platforms: ['mac'], label: '⌃⌘F' },
      { key: 'F11', platforms: ['windows', 'linux'], label: 'F11' },
    ],
  },
  {
    id: 'view.toggleAfAreas',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyA', modifiers: ['alt'], label: { mac: '⌥A', windows: 'Alt+A', linux: 'Alt+A' } }],
  },
  {
    id: 'view.toggleFaces',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [{ code: 'KeyF', modifiers: ['shift'], label: { mac: '⇧F', windows: 'Shift+F', linux: 'Shift+F' } }],
  },
  {
    id: 'view.cycleBackground',
    contexts: ['content', 'media-viewer', 'image-viewer'],
    defaultBindings: [
      { code: 'KeyB', modifiers: ['shift'], label: { mac: '⇧B', windows: 'Shift+B', linux: 'Shift+B' } },
    ],
  },
  ...VIEW_BACKGROUND_SHORTCUTS.map(({ actionId }) => ({
    id: actionId,
    contexts: ['content', 'media-viewer', 'image-viewer'] as const,
    defaultBindings: [],
  })),
  {
    id: 'view.togglePane',
    contexts: ['image-viewer'],
    defaultBindings: [{ key: 'Tab', label: 'Tab' }],
  },

] as const;

const shortcutMap = new Map<ShortcutActionId, ShortcutDefinition>(
  SHORTCUTS.map((shortcut) => [shortcut.id, shortcut]),
);

export function getShortcut(actionId: ShortcutActionId): ShortcutDefinition {
  const shortcut = shortcutMap.get(actionId);
  if (!shortcut) {
    throw new Error(`Unknown shortcut action: ${actionId}`);
  }
  return shortcut;
}

export function getShortcutsByContext(context: ShortcutContext): readonly ShortcutDefinition[] {
  return SHORTCUTS.filter((shortcut) => shortcut.contexts.includes(context));
}

export function getShortcutLabels(
  actionId: ShortcutActionId,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): string[] {
  return getShortcut(actionId).defaultBindings
    .filter((binding) => isBindingAvailableOnPlatform(binding, platform))
    .map((binding) => getBindingLabel(binding, platform));
}

export function getShortcutLabel(
  actionId: ShortcutActionId,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): string {
  return getShortcutLabels(actionId, platform)[0] ?? '';
}

export function matchesShortcut(
  actionId: ShortcutActionId,
  event: ShortcutEventLike,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): boolean {
  return getShortcut(actionId).defaultBindings.some((binding) => matchesBinding(binding, event, platform));
}

export function findShortcutMatches(
  context: ShortcutContext,
  event: ShortcutEventLike,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): ShortcutActionId[] {
  return getShortcutsByContext(context)
    .filter((shortcut) => shortcut.defaultBindings.some((binding) => matchesBinding(binding, event, platform)))
    .map((shortcut) => shortcut.id);
}

export function getShortcutConflicts(
  context: ShortcutContext,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): Array<{ signature: string; actions: ShortcutActionId[] }> {
  const actionsBySignature = new Map<string, ShortcutActionId[]>();

  for (const shortcut of getShortcutsByContext(context)) {
    for (const binding of shortcut.defaultBindings) {
      if (!isBindingAvailableOnPlatform(binding, platform)) continue;
      for (const signature of getBindingSignatures(binding, platform)) {
        const actions = actionsBySignature.get(signature) ?? [];
        actions.push(shortcut.id);
        actionsBySignature.set(signature, actions);
      }
    }
  }

  return Array.from(actionsBySignature.entries())
    .filter(([, actions]) => actions.length > 1)
    .map(([signature, actions]) => ({ signature, actions }));
}

export function getBindingLabel(
  binding: ShortcutBinding,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): string {
  if (typeof binding.label === 'string') return binding.label;
  return binding.label[platform] ?? binding.label.default ?? '';
}

export function getBindingSignature(
  binding: ShortcutBinding,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): string {
  return getBindingSignatures(binding, platform)[0];
}

function getBindingSignatures(
  binding: ShortcutBinding,
  platform: ShortcutPlatform = DEFAULT_PLATFORM,
): string[] {
  const modifiers = (binding.modifiers ?? []).map((modifier) =>
    modifier === 'cmdOrCtrl' ? (platform === 'mac' ? 'meta' : 'ctrl') : modifier,
  );
  modifiers.sort();
  const baseSignature = [...modifiers, binding.code ?? '', binding.key ?? ''].join('+');

  if (!binding.allowShift || modifiers.includes('shift')) {
    return [baseSignature];
  }

  const shiftedModifiers = [...modifiers, 'shift'];
  shiftedModifiers.sort();
  return [baseSignature, [...shiftedModifiers, binding.code ?? '', binding.key ?? ''].join('+')];
}

function matchesBinding(
  binding: ShortcutBinding,
  event: ShortcutEventLike,
  platform: ShortcutPlatform,
): boolean {
  if (!isBindingAvailableOnPlatform(binding, platform)) return false;
  if (binding.key && event.key !== binding.key) return false;
  if (binding.code && !matchesKeyCode(binding.code, event)) return false;

  const modifiers = new Set(binding.modifiers ?? []);
  const expectsCtrl = modifiers.has('ctrl') || (modifiers.has('cmdOrCtrl') && platform !== 'mac');
  const expectsMeta = modifiers.has('meta') || (modifiers.has('cmdOrCtrl') && platform === 'mac');

  return Boolean(event.ctrlKey) === expectsCtrl
    && Boolean(event.metaKey) === expectsMeta
    && Boolean(event.altKey) === modifiers.has('alt')
    && (binding.allowShift && !modifiers.has('shift')
      ? true
      : Boolean(event.shiftKey) === modifiers.has('shift'));
}

function isBindingAvailableOnPlatform(binding: ShortcutBinding, platform: ShortcutPlatform): boolean {
  return !binding.platforms || binding.platforms.includes(platform);
}

// Bindings match the character the active layout produces, not the physical
// QWERTY slot of event.code. On AZERTY the key labelled "Q" sits on the
// physical KeyA position, so matching by code made Cmd-Q trigger Select All
// (and swallowed the system quit accelerator); the comma lives on the
// physical Semicolon slot, breaking Cmd-, too. Latin layouts (including
// Dvorak and Colemak) therefore match by character; non-Latin layouts
// (Cyrillic, Greek, ...) fall back to the physical key so shortcuts stay
// reachable when event.key is not an ASCII character. Digits keep physical
// matching because shifted digit slots produce symbols, not digits.
const CODE_CHAR: Record<string, string> = {
  Comma: ',',
  Period: '.',
  Slash: '/',
  Semicolon: ';',
  Quote: "'",
  Backquote: '`',
  Backslash: '\\',
  BracketLeft: '[',
  BracketRight: ']',
  Minus: '-',
  Equal: '=',
};

function matchesKeyCode(code: string, event: ShortcutEventLike): boolean {
  const expected = /^Key([A-Z])$/.exec(code)?.[1]?.toLowerCase() ?? CODE_CHAR[code];
  const key = event.key ?? '';
  if (expected && key.length === 1 && /[\x20-\x7E]/.test(key)) {
    return key.toLowerCase() === expected;
  }
  return event.code === code;
}
