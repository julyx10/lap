import { describe, expect, it, vi } from 'vitest';
import { createMetadataSyncTracker } from '@/features/file-info/lib/metadataSync';

function setup(field: 'rating' | 'culling_flag' | 'is_favorite' = 'rating') {
  const tracker = createMetadataSyncTracker(field);
  const applied: Array<[number, number]> = [];
  const commits: Array<[number, number, boolean]> = [];
  const errors: Array<[number, number | null]> = [];
  const resolvers: Array<(value: number | null) => void> = [];
  const persist = vi.fn(
    () =>
      new Promise<number | null>((resolve) => {
        resolvers.push(resolve);
      }),
  );
  const enqueue = (value: number) =>
    tracker.enqueueMetadataUpdate({
      fileId: 1,
      value,
      knownConfirmed: 3,
      pane: 'left',
      advance: true,
      applyOptimistic: (id, next) => applied.push([id, next]),
      persist,
      onCommit: (id, next, settled) => commits.push([id, next, settled]),
      onError: (id, confirmed) => errors.push([id, confirmed]),
    });
  return {
    tracker,
    applied,
    commits,
    errors,
    persist,
    enqueue,
    resolve: (value: number | null) => resolvers.shift()?.(value),
  };
}

describe('metadata sync tracker', () => {
  it('applies optimistically and commits the persisted value', async () => {
    const fixture = setup();
    const promise = fixture.enqueue(5);
    expect(fixture.applied).toEqual([[1, 5]]);
    fixture.resolve(5);
    await promise;
    expect(fixture.commits).toEqual([[1, 5, true]]);
    expect(fixture.errors).toEqual([]);
  });

  it('clamps values to the field range', async () => {
    const fixture = setup('rating');
    const promise = fixture.enqueue(99);
    expect(fixture.applied).toEqual([[1, 5]]);
    fixture.resolve(5);
    await promise;
  });

  it('rolls back on failure', async () => {
    const fixture = setup();
    const promise = fixture.enqueue(4);
    fixture.resolve(null);
    await promise;
    expect(fixture.errors).toEqual([[1, 3]]);
    expect(fixture.commits).toEqual([]);
  });

  it('serializes rapid updates and reports only the settled advance', async () => {
    const fixture = setup();
    const first = fixture.enqueue(4);
    const second = fixture.enqueue(5);
    expect(fixture.persist).toHaveBeenCalledTimes(1);
    fixture.resolve(4);
    await vi.waitFor(() => expect(fixture.persist).toHaveBeenCalledTimes(2));
    fixture.resolve(5);
    await Promise.all([first, second]);
    expect(fixture.applied).toEqual([
      [1, 4],
      [1, 5],
    ]);
    expect(fixture.commits).toEqual([
      [1, 4, false],
      [1, 5, true],
    ]);
  });

  it('applies pending metadata to loaded file info', () => {
    const fixture = setup();
    const info: any = { id: 1, rating: 1 };
    fixture.tracker.beginFileInfoLoad('left');
    fixture.tracker.applyPendingMetadata(info);
    expect(info.rating).toBe(1);
    const request = fixture.tracker.beginFileInfoLoad('left');
    expect(fixture.tracker.isCurrentFileInfoLoad('left', request, 1, 1)).toBe(true);
    expect(fixture.tracker.isCurrentFileInfoLoad('right', request, 1, 1)).toBe(false);
  });
});
