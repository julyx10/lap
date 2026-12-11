// Persisted-state storage shim: reads stay synchronous against localStorage, writes are
// debounced so per-frame store mutations (splitter drags, search typing, index progress)
// stop stringifying and writing the whole config on every change.
let timer = null;
const pending = new Map();
function flush() {
  for (const [key, value] of pending) {
    try {
      if (value === undefined) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    } catch (error) {
      console.error('persist failed:', error);
    }
  }
  pending.clear();
}
export const debouncedLocalStorage = {
  getItem: (key) => localStorage.getItem(key),
  setItem: (key, value) => {
    pending.set(key, value);
    clearTimeout(timer);
    timer = setTimeout(flush, 500);
  },
  removeItem: (key) => {
    pending.set(key, undefined);
    clearTimeout(timer);
    timer = setTimeout(flush, 500);
  },
};
