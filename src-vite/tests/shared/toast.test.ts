import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useToast } from '@/shared/lib/toast';

describe('toast store', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useToast().items.splice(0);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('adds typed toasts and expires them', () => {
    const toast = useToast();
    const id = toast.success('Saved');
    expect(toast.items).toContainEqual(expect.objectContaining({ id, message: 'Saved', type: 'success' }));
    vi.advanceTimersByTime(1600);
    expect(toast.items).toHaveLength(0);
  });

  it('ignores blank messages and caps each placement', () => {
    const toast = useToast();
    expect(toast.info('   ')).toBe(0);
    toast.info('1');
    toast.info('2');
    toast.info('3');
    toast.info('4');
    expect(toast.items).toHaveLength(3);
    expect(toast.items.map((item) => item.message)).toEqual(['2', '3', '4']);
  });

  it('removes explicitly and by id', () => {
    const toast = useToast();
    const a = toast.info('a');
    const b = toast.warning('b');
    toast.removeToast(a);
    expect(toast.items.map((item) => item.id)).toEqual([b]);
  });
});
