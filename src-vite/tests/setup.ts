import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => undefined),
  Channel: class Channel<T = unknown> {
    onmessage: ((message: T) => void) | null = null;
  },
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
  once: vi.fn(async () => () => {}),
}));

vi.mock('@tauri-apps/api/webviewWindow', () => ({
  getCurrentWebviewWindow: () => ({ label: 'main', emit: vi.fn(async () => {}) }),
  WebviewWindow: class WebviewWindow {
    static getByLabel = vi.fn(async () => null);
  },
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  ask: vi.fn(async () => false),
  open: vi.fn(async () => null),
  message: vi.fn(async () => {}),
}));

vi.mock('@tauri-apps/plugin-os', () => ({
  locale: vi.fn(async () => 'en-US'),
}));

if (!('ResizeObserver' in globalThis)) {
  class ResizeObserverMock {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  Object.defineProperty(globalThis, 'ResizeObserver', { value: ResizeObserverMock });
}
