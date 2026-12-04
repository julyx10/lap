import { describe, expect, it } from 'vitest';
import { buildCountryChildren } from '@/features/map/locationTree';
import {
  buildPhotoClusterIndex,
  clusterPhotoPoints,
  createPhotoClusterCache,
  photoClusterInView,
  projectPhotoPoint,
} from '@/features/map/mapClusters';

describe('location tree', () => {
  const regions = [
    { admin1: 'Bavaria', counts: [2], names: [] },
    { admin1: null, counts: [1, 3], names: ['Berlin', 'Munich'] },
  ];

  it('merges regions and direct places with stable sorting', () => {
    expect(buildCountryChildren(regions, 0, 'en').map((c) => c.name)).toEqual(['Bavaria', 'Berlin', 'Munich']);
    expect(buildCountryChildren(regions, 1, 'en').map((c) => c.name)).toEqual(['Munich', 'Berlin', 'Bavaria']);
    expect(buildCountryChildren(regions, 2, 'en').map((c) => c.name)).toEqual(['Berlin', 'Bavaria', 'Munich']);
    expect(buildCountryChildren(regions, 3, 'en').map((c) => c.name)).toEqual(['Munich', 'Bavaria', 'Berlin']);
  });
});

describe('photo clusters', () => {
  const project = (point: any, zoom = 0) => ({ x: point.lon * zoom, y: point.lat * zoom });
  const points = [
    { id: 1, lat: 0, lon: 0, count: 1 },
    { id: 2, lat: 0, lon: 0.00001, count: 1 },
    { id: 3, lat: 1, lon: 1, count: 1 },
  ];

  it('projects and clusters nearby points', () => {
    const projected = projectPhotoPoint({ lat: 0, lon: 0 }, 10);
    expect(projected.x).toBeCloseTo(131072, 0);
    expect(projected.y).toBeCloseTo(131072, 0);
    const clusters = clusterPhotoPoints(points, project, 0, 48);
    expect(clusters.reduce((sum, cluster) => sum + cluster.count, 0)).toBe(3);
  });

  it('builds a zoom index and tests visibility', () => {
    const index = buildPhotoClusterIndex(points, project, 3);
    expect(index.size).toBeGreaterThan(0);
    const cluster = clusterPhotoPoints(points, project, 0, 48)[0];
    expect(photoClusterInView(cluster, 1, { min: { x: -1000, y: -1000 }, max: { x: 1000, y: 1000 } })).toBe(true);
    const cache = createPhotoClusterCache();
    expect(cache).toBeTruthy();
  });
});
