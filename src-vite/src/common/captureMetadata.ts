function isValidLatLon(latitude: number, longitude: number): boolean {
  return Number.isFinite(latitude)
    && Number.isFinite(longitude)
    && Math.abs(latitude) <= 90
    && Math.abs(longitude) <= 180;
}

export function timestampToLocalInputValue(timestamp: unknown): string {
  const ts = Number(timestamp);
  if (timestamp == null || timestamp === '' || !Number.isFinite(ts)) return '';
  const date = new Date(ts * 1000);
  if (Number.isNaN(date.getTime())) return '';
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function localInputValueToTimestamp(value: string): number | null {
  const match = String(value || '').trim().match(/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = match[6] !== undefined ? Number(match[6]) : 0;
  const date = new Date(year, month - 1, day, hour, minute, second, 0);
  if (
    date.getFullYear() !== year
    || date.getMonth() !== month - 1
    || date.getDate() !== day
    || date.getHours() !== hour
    || date.getMinutes() !== minute
    || date.getSeconds() !== second
  ) {
    return null;
  }
  return Math.floor(date.getTime() / 1000);
}

export function computeShiftOffsetSeconds({
  direction = 1,
  days = 0,
  hours = 0,
  minutes = 0,
  seconds = 0,
}: {
  direction?: 1 | -1;
  days?: number;
  hours?: number;
  minutes?: number;
  seconds?: number;
}): number {
  const sanitizeUnit = (value: number) => (Number.isFinite(value) ? Math.max(0, Math.trunc(value)) : 0);
  const total = sanitizeUnit(Number(days)) * 86400
    + sanitizeUnit(Number(hours)) * 3600
    + sanitizeUnit(Number(minutes)) * 60
    + sanitizeUnit(Number(seconds));
  return direction * total;
}

const LAST_PICKED_GPS_KEY = 'lap.lastPickedGpsLocation';

export interface SavedMapLocation {
  latitude: number;
  longitude: number;
  zoom: number;
}

export function clampInitialMapZoom(zoom: unknown, fallback = 10): number {
  const num = Number(zoom);
  if (!Number.isFinite(num)) return fallback;
  return Math.min(Math.max(Math.round(num), 4), 13);
}

export function loadLastPickedLocation(): SavedMapLocation | null {
  try {
    if (typeof localStorage === 'undefined') return null;
    const raw = localStorage.getItem(LAST_PICKED_GPS_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    const latitude = Number(parsed?.latitude);
    const longitude = Number(parsed?.longitude);
    if (!isValidLatLon(latitude, longitude)) return null;
    return {
      latitude,
      longitude,
      zoom: clampInitialMapZoom(parsed?.zoom, 10),
    };
  } catch {
    return null;
  }
}

export function saveLastPickedLocation(latitude: number, longitude: number, zoom = 10): void {
  if (!isValidLatLon(latitude, longitude)) return;
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.setItem(LAST_PICKED_GPS_KEY, JSON.stringify({
      latitude,
      longitude,
      zoom: clampInitialMapZoom(zoom, 10),
    }));
  } catch {
    // Ignore storage errors in restricted environments.
  }
}
