import { getCurrentWindow } from '@tauri-apps/api/window';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { ref } from 'vue';

export const PREVIEW_WINDOW_FOCUS_RESTORED = 'preview-window-focus-restored';
export const previewWindowLayoutSuspended = ref(false);

export async function setWindowsFullscreen(appWindow: ReturnType<typeof getCurrentWindow>, fullscreen: boolean) {
  if (fullscreen) await appWindow.setShadow(false);
  try {
    await appWindow.setFullscreen(fullscreen);
  } catch (error) {
    if (fullscreen) await appWindow.setShadow(true).catch(console.error);
    throw error;
  }
  if (!fullscreen) await appWindow.setShadow(true).catch(console.error);
}

export function capturePreviewViewport() {
  const { innerWidth, innerHeight } = window;
  return (previousWidth: number, previousHeight: number, allowOriginal = true) => {
    const appWindow = getCurrentWindow();
    return new Promise<boolean>(resolve => {
      let finished = false;
      let generation = 0;
      const finish = (matched: boolean) => {
        if (finished) return;
        finished = true;
        clearTimeout(timer);
        window.removeEventListener('resize', check);
        resolve(matched);
      };
      const check = async () => {
        const id = ++generation;
        const { innerWidth: width, innerHeight: height } = window;
        if (allowOriginal && width === innerWidth && height === innerHeight) {
          finish(true);
          return;
        }
        if (width === previousWidth && height === previousHeight) return;
        const size = await appWindow.innerSize().catch(() => undefined);
        const scale = window.devicePixelRatio || 1;
        if (id === generation && size && width === window.innerWidth && height === window.innerHeight
          && Math.abs(width - size.width / scale) <= 1
          && Math.abs(height - size.height / scale) <= 1) finish(true);
      };
      const timer = setTimeout(() => finish(false), 1000);
      window.addEventListener('resize', check);
      void check();
    });
  };
}

// Module state belongs to the main webview, not to an individual preview.
let queue: Promise<unknown> = Promise.resolve();
let recoveryGeneration = 0;
let stopRecovery: (() => void) | undefined;

export function runPreviewWindowOperation<T>(
  operation: (cancelFocusRecovery: () => void) => Promise<T>,
): Promise<T> {
  const result = queue.then(() => operation(() => {
    // The caller first checks whether it will actually change the window.
    // A queued no-op must preserve recovery from the preceding operation.
    ++recoveryGeneration;
    stopRecovery?.();
    stopRecovery = undefined;
  }));
  queue = result.catch(() => {});
  return result;
}

export async function recoverPreviewWindowFocus() {
  const generation = ++recoveryGeneration;
  stopRecovery?.();
  const appWindow = getCurrentWindow();
  const restore = async () => {
    try {
      if (generation !== recoveryGeneration || !(await appWindow.isFocused())) return;
      if (generation !== recoveryGeneration) return;
      await getCurrentWebview().setFocus();
      if (generation === recoveryGeneration) {
        window.dispatchEvent(new Event(PREVIEW_WINDOW_FOCUS_RESTORED));
      }
    } catch (error) {
      console.error('Failed to restore preview window focus', error);
    }
  };
  // macOS's final resize follows the native fullscreen animation/style restore.
  // This listener survives preview unmount, but is cancelled before another
  // preview starts a window operation so it cannot interfere with that session.
  const unlisten = await appWindow.onResized(() => { void restore(); });
  if (generation !== recoveryGeneration) {
    unlisten();
    return;
  }
  const timer = setTimeout(() => {
    if (generation === recoveryGeneration) {
      stopRecovery?.();
      stopRecovery = undefined;
      ++recoveryGeneration;
    }
  }, 2000);
  stopRecovery = () => { clearTimeout(timer); unlisten(); };
  await restore();
}
