/** Coalesce a burst of catalog mutations into the latest refresh. */
export function createBatchedRefresh(refresh, delayMs = 200) {
  let timer = null;
  let running = false;
  let disposed = false;
  let revision = 0;
  const pending = new Set();

  const scheduleFlush = () => {
    if (disposed || timer !== null) return;
    timer = setTimeout(() => {
      timer = null;
      void flush();
    }, delayMs);
  };

  const flush = async () => {
    if (disposed || running || pending.size === 0) return;
    const batch = [...pending];
    pending.clear();
    const batchRevision = revision;
    running = true;
    try {
      await refresh(batch, () => !disposed && revision === batchRevision);
    } catch (error) {
      console.error('Batched refresh failed:', error);
    } finally {
      running = false;
      if (pending.size > 0) scheduleFlush();
    }
  };

  return {
    schedule(items) {
      if (disposed) return;
      for (const item of items) pending.add(item);
      if (items.length === 0) return;
      revision += 1;
      if (timer !== null) clearTimeout(timer);
      timer = null;
      scheduleFlush();
    },
    dispose() {
      disposed = true;
      revision += 1;
      pending.clear();
      if (timer !== null) clearTimeout(timer);
      timer = null;
    },
  };
}
