import { ref } from 'vue';
import { getGeoI18n } from './api';

type GeoI18nPack = {
  a: Record<string, string>;
  c: Record<string, string>;
};

const EMPTY_PACK: GeoI18nPack = { a: {}, c: {} };
const packCache = new Map<string, GeoI18nPack>();
const inflight = new Map<string, Promise<GeoI18nPack>>();

// Reactive version counter so Vue computeds/templates re-evaluate once a locale pack loads.
export const geoI18nVersion = ref(0);

function normalizeLocale(locale?: string | null): string {
  const raw = String(locale || '').trim();
  if (!raw || raw.toLowerCase().startsWith('en')) return 'en';
  return raw;
}

export function ensureGeoI18nLoaded(locale?: string | null): Promise<GeoI18nPack> {
  const norm = normalizeLocale(locale);
  if (norm === 'en') return Promise.resolve(EMPTY_PACK);
  const cached = packCache.get(norm);
  if (cached) return Promise.resolve(cached);
  const existing = inflight.get(norm);
  if (existing) return existing;

  const promise = Promise.resolve(getGeoI18n(norm))
    .then((jsonStr: string) => {
      const parsed = JSON.parse(jsonStr || '{}');
      const pack: GeoI18nPack = {
        a: parsed?.a && typeof parsed.a === 'object' ? parsed.a : {},
        c: parsed?.c && typeof parsed.c === 'object' ? parsed.c : {},
      };
      packCache.set(norm, pack);
      geoI18nVersion.value += 1;
      return pack;
    })
    .catch(() => {
      packCache.set(norm, EMPTY_PACK);
      return EMPTY_PACK;
    })
    .finally(() => {
      inflight.delete(norm);
    });

  inflight.set(norm, promise);
  return promise;
}

function getPackForLocale(locale?: string | null): GeoI18nPack {
  // Touch reactive ref so Vue tracks updates when async load finishes
  void geoI18nVersion.value;
  const norm = normalizeLocale(locale);
  if (norm === 'en') return EMPTY_PACK;
  const cached = packCache.get(norm);
  if (cached) return cached;
  void ensureGeoI18nLoaded(norm);
  return EMPTY_PACK;
}

export function getLocalizedAdmin1(cc: string | null | undefined, admin1: string | null | undefined, locale?: string | null): string {
  const raw = String(admin1 || '');
  if (!raw) return '';
  const pack = getPackForLocale(locale);
  if (cc) {
    const hit = pack.a[`${cc}|${raw}`];
    if (hit) return hit;
  }
  return raw;
}

export function getLocalizedCity(cc: string | null | undefined, city: string | null | undefined, locale?: string | null): string {
  const raw = String(city || '');
  if (!raw) return '';
  const pack = getPackForLocale(locale);
  if (cc) {
    const hit = pack.c[`${cc}|${raw}`];
    if (hit) return hit;
  }
  return raw;
}
