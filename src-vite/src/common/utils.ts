import { onBeforeUnmount } from 'vue';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { useUIStore } from '@/stores/uiStore';
import { config } from '@/common/config';
import { appendRawDisplayParams, rawDisplayKey, getRawDisplayOptions, type RawDisplayOptions } from './rawDisplay';

/// get the current operating system (mac, win, linux, or '')
export function getOS() {
  const userAgent = navigator.userAgent;

  if (userAgent.includes('Mac')) {
    return 'mac';
  } else if (userAgent.includes('Win')) {
    return 'win';
  } else if (userAgent.includes('Linux') || userAgent.includes('X11')) {
    return 'linux';
  } else {
    return '';
  }
}

export const isMac = getOS() === 'mac';
export const isWin = getOS() === 'win';
export const isLinux = getOS() === 'linux';
export const separator = isWin ? '\\' : '/';

// scale values for window size and font size
export const SCALE_VALUES = [0.8, 0.9, 1, 1.1, 1.2];

/// get the select options for a dropdown list
export function getSelectOptions(options: string[]): { label: string, value: number }[] {
  const result = [];
  for (let i = 0; options && i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }
  return result;
}

/// get the file extension
export function getFileExtension(fileName: string): string {
  return fileName.split('.').pop() || '';
}

export function formatRawPairBadge(companionPath?: string | null): string {
  const extension = getFileExtension(companionPath || '').toLowerCase();
  return ['heic', 'heif', 'hif'].includes(extension) ? 'RAW+HEIC' : 'RAW+JPEG';
}

/// get the seconds of slide show interval
export function getSlideShowInterval(interval: number): number {
  return [1, 3, 5, 10, 15, 30][interval] || 1;
}

/// get days elapsed since the timestamp
export function getDaysElapsed(timestamp: number): number {
  if (!timestamp) {
    return 0;
  }
  const currentTimestamp = Date.now() / 1000;
  const diff = currentTimestamp - timestamp;
  return Math.floor(diff / (60 * 60 * 24));
}

/// Date/time formatting via Intl.DateTimeFormat (ICU/CLDR), which produces the
/// correct regional format on macOS, Windows, and Linux without per-locale
/// pattern strings. The locale source is chosen by config.settings.dateTimeFormat:
/// 0 = follow the system region, 1 = follow the app language.
export type DateTimeStyle =
  | 'year' | 'month' | 'date' | 'date_long' | 'month_date'
  | 'date_long_with_weekday' | 'date_time' | 'date_time_long';

const DATE_TIME_STYLE_OPTIONS: Record<DateTimeStyle, Intl.DateTimeFormatOptions> = {
  year: { year: 'numeric' },
  month: { month: 'long', year: 'numeric' },
  date: { dateStyle: 'short' },
  date_long: { dateStyle: 'long' },
  month_date: { month: 'long', day: 'numeric' },
  date_long_with_weekday: { dateStyle: 'full' },
  date_time: { dateStyle: 'short', timeStyle: 'medium' },
  date_time_long: { dateStyle: 'long', timeStyle: 'medium' },
};

// Intl.DateTimeFormat construction is relatively expensive and dates render a
// lot (grids, lists), so cache one formatter per (locale, style).
const dateTimeFormatters = new Map<string, Intl.DateTimeFormat>();

function resolveDateTimeLocale(): string | undefined {
  if (Number(config.settings.dateTimeFormat) === 1) {
    return config.settings.language || undefined;
  }
  return config.systemLocale || navigator.language || undefined;
}

/// Format a Date with a named style, honoring the date/time-format setting.
export function formatDateTimeWithStyle(date: Date, style: DateTimeStyle): string {
  const locale = resolveDateTimeLocale();
  const key = `${locale || 'auto'}|${style}`;
  try {
    let formatter = dateTimeFormatters.get(key);
    if (!formatter) {
      formatter = new Intl.DateTimeFormat(locale, DATE_TIME_STYLE_OPTIONS[style] || DATE_TIME_STYLE_OPTIONS.date);
      dateTimeFormatters.set(key, formatter);
    }
    return formatter.format(date);
  } catch (e) {
    return '';
  }
}

/// format timestamp (unix seconds) to string using a named DateTimeStyle
export function formatTimestamp(timestamp: number, style: DateTimeStyle): string {
  if (!timestamp || isNaN(timestamp)) return '';
  return formatDateTimeWithStyle(new Date(timestamp * 1000), style);
}

/// format relative time string using i18n keys
export function formatRelativeTime(timestamp: number, t: (key: string, data?: any) => string): string {
  if (!timestamp || isNaN(timestamp)) return '';
  
  const now = Date.now() / 1000;
  const diff = now - timestamp;
  const absDiff = Math.abs(diff);

  if (absDiff < 10) {
    return t('format.relative_time.just_now');
  }
  if (absDiff < 60) {
    return t('format.relative_time.seconds', { count: Math.floor(absDiff) });
  }
  const minutes = Math.floor(absDiff / 60);
  if (minutes < 60) {
    return t('format.relative_time.minutes', { count: minutes });
  }
  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    return t('format.relative_time.hours', { count: hours });
  }
  const days = Math.floor(hours / 24);
  if (days < 7) {
    return t('format.relative_time.days', { count: days });
  }
  const weeks = Math.floor(days / 7);
  if (weeks < 4) {
    return t('format.relative_time.weeks', { count: weeks });
  }
  const months = Math.floor(days / 30);
  if (months < 12) {
    return t('format.relative_time.months', { count: months });
  }
  const years = Math.floor(days / 365);
  return t('format.relative_time.years', { count: years });
}

/// format date (y, 1-based month, d) to string using a named DateTimeStyle
export function formatDate(year: number, month: number, date: number, style: DateTimeStyle): string {
  return formatDateTimeWithStyle(new Date(year, month - 1, date), style);
}

/// get the date range of a month
export function getCalendarDateRange(year: number, month: number, date: number) {
  let startDate = 0;
  let endDate = 0;

  if (month === -1) { // -1 means selecting a year
    startDate = new Date(year, 0, 1).getTime() / 1000;
    endDate = new Date(year + 1, 0, 1).getTime() / 1000;
  }
  else if (date === -1) { // -1 means selecting a month
    startDate = new Date(year, month - 1, 1).getTime() / 1000;
    endDate = new Date(year, month, 1).getTime() / 1000;
  }
  else {  // otherwise, get files by date
    startDate = new Date(year, month - 1, date).getTime() / 1000;
    endDate = new Date(year, month - 1, date + 1).getTime() / 1000;
  }
  return [startDate, endDate];
}

/// Total size of a displayed item, including a paired companion.
export function getMediaItemSize(file: { size?: number | null; companion_size?: number | null } | null | undefined): number {
  return Number(file?.size ?? 0) + Number(file?.companion_size ?? 0);
}

/// format file size to string
export function formatFileSize(bytes: number): string {
  if (bytes == null) return '';
  if (bytes === 0) return '0 KB';

  const sizes = ['KB', 'MB', 'GB', 'TB'];
  const i = Math.max(Math.floor(Math.log(bytes) / Math.log(1024)) - 1, 0);
  const fileSize = bytes / Math.pow(1024, i + 1);
  return i === 0 ? `${fileSize.toFixed(0)} ${sizes[i]}` : `${fileSize.toFixed(2)} ${sizes[i]}`;
}

/// format dimension text (width x height - pixel count)
export function formatDimensionText(
  width: number,
  height: number,
  showRatio: boolean = false
): string {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) return '';

  const pixel = width * height;
  let pixelText: string;
  if (pixel >= 1_000_000) {
    pixelText = `(${(pixel / 1_000_000).toFixed(1)} MP)`;
  } else {
    pixelText = `(${pixel.toLocaleString()} px)`;
  }

  const ratioText = showRatio ? formatAspectRatio(width, height) : null;
  const ratioStr = ratioText ? ` · ${ratioText}` : '';

  return `${width} × ${height}${ratioStr} ${pixelText}`;
}

// ---- internal helpers ----

const COMMON_RATIOS: { w: number; h: number; label: string }[] = [
  { w: 1,  h: 1,  label: '1:1'   },
  { w: 2,  h: 1,  label: '2:1'   },
  { w: 1,  h: 2,  label: '1:2'   },
  { w: 4,  h: 3,  label: '4:3'   },
  { w: 3,  h: 4,  label: '3:4'   },
  { w: 3,  h: 2,  label: '3:2'   },
  { w: 2,  h: 3,  label: '2:3'   },
  { w: 16, h: 9,  label: '16:9'  },
  { w: 9,  h: 16, label: '9:16'  },
  { w: 16, h: 10, label: '16:10' },
  { w: 10, h: 16, label: '10:16' },
  { w: 5,  h: 4,  label: '5:4'   },
];

const FLOAT_EPSILON = 0.001;
const MAX_SIMPLIFIED_DENOMINATOR = 20;

function gcd(a: number, b: number): number {
  if (!Number.isFinite(a) || !Number.isFinite(b)) return 1;
  return b === 0 ? a : gcd(b, a % b);
}

function formatAspectRatio(width: number, height: number): string | null {
  const actualRatio = width / height;

  for (const { w, h, label } of COMMON_RATIOS) {
    if (Math.abs(actualRatio - w / h) < FLOAT_EPSILON) {
      return label;
    }
  }

  const divisor = gcd(width, height);
  const sw = width / divisor;
  const sh = height / divisor;
  if (sw <= MAX_SIMPLIFIED_DENOMINATOR && sh <= MAX_SIMPLIFIED_DENOMINATOR) {
    return `${sw}:${sh}`;
  }

  return `${actualRatio.toFixed(2)}:1`;
}

/// Duration badge text for video items.
export function formatVideoDurationBadge(file?: { file_type?: number | null; duration?: number | null } | null): string {
  const duration = Number(file?.duration);
  return file?.file_type === 2 && Number.isFinite(duration) && duration > 0
    ? formatDuration(duration)
    : '';
}

/// format duration to string
export function formatDuration(seconds: number): string {
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const secs = seconds % 60;

  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
  } else {
    return `${minutes}:${String(secs).padStart(2, '0')}`;
  }
}

/** Display latitude first in DMS; rounding total seconds handles minute/degree carry. */
export function formatGpsCoordinates(latitude: number | string | null | undefined, longitude: number | string | null | undefined): string {
  if (latitude == null || longitude == null || String(latitude).trim() === '' || String(longitude).trim() === '') return '';
  const lat = Number(latitude);
  const lon = Number(longitude);
  if (!Number.isFinite(lat) || !Number.isFinite(lon) || Math.abs(lat) > 90 || Math.abs(lon) > 180) return '';
  const format = (value: number, positive: string, negative: string) => {
    const hundredths = Math.round(Math.abs(value) * 360000);
    const degrees = Math.floor(hundredths / 360000);
    const minutes = Math.floor((hundredths % 360000) / 6000);
    const seconds = ((hundredths % 6000) / 100).toFixed(2);
    return `${degrees}°${String(minutes).padStart(2, '0')}′${seconds.padStart(5, '0')}″ ${value < 0 ? negative : positive}`;
  };
  return `${format(lat, 'N', 'S')}, ${format(lon, 'E', 'W')}`;
}

/// format camera
export function formatCameraInfo(make: string, model: string): string {
  if (!make && !model) return "";

  if (!make) return model;
  if (!model) return make;

  if (model.toLowerCase().includes(make.toLowerCase())) {
    return model;
  }

  return `${make} ${model}`;
}

/// format geographic location
export function formatGeoLocation(file?: { geo_name?: string | null; geo_admin2?: string | null; geo_admin1?: string | null; geo_cc?: string | null } | null, lang = 'en'): string {
  if (!file) return '';
  return [
    file.geo_name,
    file.geo_admin2,
    file.geo_admin1,
    file.geo_cc ? getCountryName(file.geo_cc, lang) : file.geo_cc,
  ].filter(Boolean).join(', ');
}

export interface LocationBreadcrumbTarget {
  cc: string | null;
  admin1: string;
  name: string;
  depth: 1 | 2 | 3;
}

export interface LocationBreadcrumbItem {
  label: string;
  path: string;
  target: LocationBreadcrumbTarget;
}

export function buildLocationBreadcrumbs(
  file?: {
    geo_name?: string | null;
    geo_admin1?: string | null;
    geo_cc?: string | null;
  } | null,
  lang = 'en',
): LocationBreadcrumbItem[] {
  if (!file) return [];
  const cc = file.geo_cc ? String(file.geo_cc).trim().toUpperCase() : null;
  const admin1 = String(file.geo_admin1 || '').trim();
  const name = String(file.geo_name || '').trim();
  const items: LocationBreadcrumbItem[] = [];

  if (cc) {
    const target: LocationBreadcrumbTarget = { cc, admin1: '', name: '', depth: 1 };
    items.push({
      label: getCountryName(cc, lang),
      path: JSON.stringify(target),
      target,
    });
  }
  if (admin1) {
    const target: LocationBreadcrumbTarget = { cc, admin1, name: '', depth: 2 };
    items.push({
      label: admin1,
      path: JSON.stringify(target),
      target,
    });
  }
  if (name) {
    const target: LocationBreadcrumbTarget = { cc, admin1, name, depth: 3 };
    items.push({
      label: name,
      path: JSON.stringify(target),
      target,
    });
  }
  return items;
}

export function formatLocationBreadcrumb(
  file?: {
    geo_name?: string | null;
    geo_admin1?: string | null;
    geo_cc?: string | null;
  } | null,
  lang = 'en',
): string {
  return buildLocationBreadcrumbs(file, lang)
    .map(item => item.label)
    .join(' > ');
}

/// Format EXIF numeric values for display without reducing the precision stored in the database.
export function formatCaptureSettingValue(value: string | null | undefined): string {
  if (!value) return '';

  return String(value).replace(/-?\d+(?:\.\d+)?/g, (numberText) => {
    const number = Number(numberText);
    if (!Number.isFinite(number)) return numberText;
    return Number(number.toFixed(2)).toString();
  });
}

/// format capture settings to string
export function formatTakenDate(file?: { e_date_time?: string | null; taken_date?: number | null } | null): string {
  return file?.e_date_time?.trim() && file.taken_date != null
    ? formatTimestamp(file.taken_date, 'date_time')
    : '';
}

export function formatCaptureSettings(
  focal_length: string,
  exposure_time: string,
  f_number: string,
  iso_speed: string,
  exposure_bias: string,
  separator = ', ',
): string {
  return [
    focal_length ? formatCaptureSettingValue(focal_length) : '',
    exposure_time ? formatCaptureSettingValue(exposure_time) : '',
    f_number ? formatCaptureSettingValue(f_number) : '',
    iso_speed ? `ISO ${formatCaptureSettingValue(iso_speed)}` : '',
    exposure_bias ? formatCaptureSettingValue(exposure_bias) : '',
  ].filter(Boolean).join(separator);
}

// Resolve the physical files represented by a selected clipboard item.
export function getClipboardItemPaths(file: {
  file_path?: string;
  media_subtype?: string;
  live_photo_video_path?: string | null;
} | null | undefined, groupRawPairs: boolean): string[] {
  if (!file?.file_path) return [];
  const grouped = file.media_subtype === 'live_photo'
    || (groupRawPairs && file.media_subtype === 'raw_jpeg_pair');
  if (!grouped) return [file.file_path];
  if (!file.live_photo_video_path) throw new Error('Companion path is unavailable');
  return [file.file_path, file.live_photo_video_path];
}

// With no grouping argument, File Info copies exactly the file it shows.
export async function copyFilePaths(
  files: Array<Parameters<typeof getClipboardItemPaths>[0]>,
  groupRawPairs?: boolean,
) {
  const paths = new Set<string>();
  for (const file of files) {
    const itemPaths = groupRawPairs === undefined
      ? (file?.file_path ? [file.file_path] : [])
      : getClipboardItemPaths(file, groupRawPairs);
    for (const path of itemPaths) paths.add(path);
  }
  if (!paths.size) return 0;
  await invoke('copy_file_paths', { filePaths: [...paths] });
  return paths.size;
}

/// get full path
export function getFullPath(path: string, name: string): string {
  return path + separator + name;
}

/// get file folder path
export function getFolderPath(filepath: string | null | undefined): string {
  if (!filepath) {
    return '';  // Return empty string for null/undefined filepath
  }
  const lastSlashIndex = filepath.lastIndexOf(separator);
  if (lastSlashIndex === -1) {
    return '';  // No folder part, return an empty string
  }
  return filepath.substring(0, lastSlashIndex);
}

/// get file folder name
export function getFolderName(path: string): string {
  const lastSlashIndex = path.lastIndexOf(separator);
  if (lastSlashIndex === -1) {
    return path;
  }
  return path.substring(lastSlashIndex + 1);
}

export function normalizePathForCompare(path: string): string {
  if (!path) return '';
  const unified = separator === '\\'
    ? path.replace(/\//g, '\\')
    : path.replace(/\\/g, '/');
  const trimmed = unified.replace(/[\\/]+$/, '');
  return separator === '\\' ? trimmed.toLowerCase() : trimmed;
}

export function isWithinRootPath(path: string, rootPath: string): boolean {
  const normalizedPath = normalizePathForCompare(path);
  const normalizedRoot = normalizePathForCompare(rootPath);
  if (!normalizedPath || !normalizedRoot) return false;
  return normalizedPath === normalizedRoot || normalizedPath.startsWith(`${normalizedRoot}${separator}`);
}

export function buildFolderBreadcrumbs(
  folderPath: string,
  rootPath = '',
  rootLabel = ''
): Array<{ label: string; path: string }> {
  if (!folderPath) return [];

  if (!rootPath || !isWithinRootPath(folderPath, rootPath)) {
    return [{ label: getFolderName(folderPath), path: folderPath }];
  }

  const normalizedRootPath = rootPath.replace(/[\\/]+$/, '');
  const items: Array<{ label: string; path: string }> = [
    { label: rootLabel || getFolderName(normalizedRootPath), path: normalizedRootPath }
  ];
  const relative = folderPath.slice(normalizedRootPath.length).split(separator).filter(Boolean);
  let currentPath = normalizedRootPath;
  for (const segment of relative) {
    currentPath = `${currentPath}${separator}${segment}`;
    items.push({ label: segment, path: currentPath });
  }
  return items;
}

export function formatFolderBreadcrumb(
  folderPath: string,
  rootPath = '',
  rootLabel = ''
): string {
  return buildFolderBreadcrumbs(folderPath, rootPath, rootLabel)
    .map(item => item.label)
    .join(' > ');
}

let _thumbLibraryId = 'default';
const THUMBNAIL_DATA_URL_CACHE_MAX_BYTES = 96 * 1024 * 1024;
const thumbnailDataUrlCache = new Map<string, { dataUrl: string; bytes: number }>();
const thumbnailDataUrlInflight = new Map<string, Promise<string>>();
let thumbnailDataUrlCacheBytes = 0;

function getThumbnailCacheKey(fileId: number, thumbnailSize = 0): string {
  return `${_thumbLibraryId}:${thumbnailSize}:${fileId}:${rawDisplayKey()}`;
}

function estimateDataUrlBytes(dataUrl: string): number {
  return dataUrl.length * 2;
}

function touchThumbnailCacheEntry(key: string, dataUrl: string) {
  const existing = thumbnailDataUrlCache.get(key);
  if (existing) {
    thumbnailDataUrlCacheBytes -= existing.bytes;
    thumbnailDataUrlCache.delete(key);
  }

  const bytes = estimateDataUrlBytes(dataUrl);
  thumbnailDataUrlCache.set(key, { dataUrl, bytes });
  thumbnailDataUrlCacheBytes += bytes;

  while (thumbnailDataUrlCacheBytes > THUMBNAIL_DATA_URL_CACHE_MAX_BYTES) {
    const oldestKey = thumbnailDataUrlCache.keys().next().value;
    if (!oldestKey) break;
    const oldest = thumbnailDataUrlCache.get(oldestKey);
    if (oldest) {
      thumbnailDataUrlCacheBytes -= oldest.bytes;
    }
    thumbnailDataUrlCache.delete(oldestKey);
  }
}

export function setThumbLibraryId(id: string) {
  const nextId = id || 'default';
  if (_thumbLibraryId !== nextId) {
    thumbnailDataUrlCache.clear();
    thumbnailDataUrlInflight.clear();
    thumbnailDataUrlCacheBytes = 0;
  }
  _thumbLibraryId = nextId;
}

export function getCachedThumbnailDataUrl(
  fileId: number | null | undefined,
  thumbnailSize = 0
): string {
  if (!fileId || fileId <= 0) return '';
  const key = getThumbnailCacheKey(fileId, thumbnailSize);
  const cached = thumbnailDataUrlCache.get(key);
  if (!cached) return '';
  touchThumbnailCacheEntry(key, cached.dataUrl);
  return cached.dataUrl;
}

export function setCachedThumbnailDataUrl(
  fileId: number | null | undefined,
  dataUrl: string,
  thumbnailSize = 0
) {
  if (!fileId || fileId <= 0 || !dataUrl.startsWith('data:image/')) return;
  touchThumbnailCacheEntry(getThumbnailCacheKey(fileId, thumbnailSize), dataUrl);
}

export function clearCachedThumbnailDataUrl(fileId: number | null | undefined, thumbnailSize = 0) {
  if (!fileId || fileId <= 0) return;
  const key = getThumbnailCacheKey(fileId, thumbnailSize);
  const existing = thumbnailDataUrlCache.get(key);
  if (existing) {
    thumbnailDataUrlCacheBytes -= existing.bytes;
  }
  thumbnailDataUrlCache.delete(key);
  thumbnailDataUrlInflight.delete(key);
}

export function getThumbnailDataUrlInflight(
  fileId: number | null | undefined,
  thumbnailSize = 0
): Promise<string> | undefined {
  if (!fileId || fileId <= 0) return undefined;
  return thumbnailDataUrlInflight.get(getThumbnailCacheKey(fileId, thumbnailSize));
}

export function setThumbnailDataUrlInflight(
  fileId: number | null | undefined,
  thumbnailSize: number,
  promise: Promise<string>
): Promise<string> {
  if (!fileId || fileId <= 0) return promise;
  const key = getThumbnailCacheKey(fileId, thumbnailSize);
  thumbnailDataUrlInflight.set(key, promise);
  promise.finally(() => {
    if (thumbnailDataUrlInflight.get(key) === promise) {
      thumbnailDataUrlInflight.delete(key);
    }
  });
  return promise;
}

export function getThumbUrl(
  fileId: number | null | undefined,
  bustCache = false,
  thumbnailSize = 0,
  fileVersion = 0,
  editVersion = '',
): string {
  if (!fileId || fileId <= 0) return '';
  if (isWin && !bustCache && !editVersion) {
    const cached = getCachedThumbnailDataUrl(fileId, thumbnailSize);
    if (cached) return cached;
  }
  const scheme = isWin ? 'http://thumb.localhost' : 'thumb://localhost';
  const base = `${scheme}/${_thumbLibraryId}/${fileId}`;
  const params = new URLSearchParams();
  appendRawDisplayParams(params);
  if (thumbnailSize > 0) params.set('size', String(thumbnailSize));
  if (fileVersion > 0) params.set('v', String(fileVersion));
  if (editVersion) params.set('editVersion', editVersion);
  if (bustCache) params.set('t', String(Date.now()));
  const query = params.toString();
  return query ? `${base}?${query}` : base;
}

export function getActiveEditVersion(file: any): string {
  if (!file || (!file.edit_version_id && !file.paired_edit_version_id)) return '';
  return (file.media_subtype === 'raw_jpeg_pair' && getRawDisplayOptions().preferPair
    ? file.paired_edit_version_id : file.edit_version_id) || '';
}

export function getEditedDimensions(file: any): [number, number] | null {
  if (!file || (!file.edit_dimensions && !file.paired_edit_dimensions)) return null;
  return (file.media_subtype === 'raw_jpeg_pair' && getRawDisplayOptions().preferPair
    ? file.paired_edit_dimensions : file.edit_dimensions) || null;
}

export function getDisplayGeometry(file: any) {
  if (!file) return file;
  const dimensions = getEditedDimensions(file);
  const width = dimensions ? dimensions[0] : Number(file.width || 0);
  const height = dimensions ? dimensions[1] : Number(file.height || 0);
  const normalizedRotate = ((Number(file.rotate || 0) % 360) + 360) % 360;
  const swapped = normalizedRotate === 90 || normalizedRotate === 270;
  if (!dimensions && !swapped) return file;
  return {
    ...file,
    width: swapped ? height : width,
    height: swapped ? width : height,
  };
}

export function getPreviewUrl(
  fileId: number | null | undefined,
  filePath?: string | null,
  bustCache = false,
  fileVersion = 0,
  forEditing = false,
  editingRawOptions?: RawDisplayOptions,
  editVersion = '',
): string {
  if (!fileId) return '';
  const isStandalone = fileId < 0 && Boolean(filePath);
  if (fileId <= 0 && !isStandalone) return '';
  const scheme = isWin ? 'http://preview.localhost' : 'preview://localhost';
  const base = isStandalone
    ? `${scheme}/standalone/0`
    : `${scheme}/${_thumbLibraryId}/${fileId}`;

  const params = new URLSearchParams();
  if (isStandalone && filePath) {
    params.set('filePath', filePath);
  }
  if (forEditing) {
    params.set('forEditing', 'true');
    if (editingRawOptions) appendRawDisplayParams(params, editingRawOptions);
  } else {
    appendRawDisplayParams(params);
  }
  if (fileVersion > 0) params.set('v', String(fileVersion));
  if (editVersion) params.set('editVersion', editVersion);

  if (filePath) {
    const uiStore = useUIStore();
    const localVersion = uiStore.getFileVersion(filePath);
    if (localVersion > 0) params.set('u', String(localVersion));
  }
  if (bustCache) params.set('t', String(Date.now()));
  const query = params.toString();
  return query ? `${base}?${query}` : base;
}

const affinityExtensions = ['af', 'afphoto', 'afdesign', 'afpub'];

export function isPreviewOnlyDocument(filePath = ''): boolean {
  const extension = getFileExtension(filePath).toLowerCase();
  return extension === 'psd' || affinityExtensions.includes(extension);
}

export function shouldUseBackendPreview(filePath = '', fileType = 0): boolean {
  if (!filePath) return false;
  if (Number(fileType) === 3) return true;

  const extension = getFileExtension(filePath).toLowerCase();
  if (isLinux && extension === 'avif') {
    return true;
  }
  return [
    ...affinityExtensions,
    'tif', 'tiff', 'jxl', 'heic', 'heif', 'hif',
    'exr', 'hdr', 'rgbe', 'psd', 'jp2', 'j2k', 'j2c', 'jpc', 'jpf', 'jpx',
    'dpx', 'dds', 'tga', 'qoi', 'fits', 'fit', 'fts'
  ].includes(extension);
}

export function getThumbnailDataUrl(
  thumb: { file_id?: number | null; error_code?: number | null; thumb_data_base64?: string | null; edit_version_id?: string | null } | null | undefined,
  placeholder = '',
  bustCache = false,
  thumbnailSize = 0,
  fileVersion = 0,
): string {
  if (!thumb || thumb.file_id == null || thumb.file_id <= 0) {
    return placeholder;
  }
  if (thumb.error_code !== 0) {
    return placeholder;
  }
  if (thumb.edit_version_id) {
    return getThumbUrl(thumb.file_id, bustCache, thumbnailSize, fileVersion, thumb.edit_version_id);
  }
  if (thumb.thumb_data_base64) {
    const mimeType = thumb.thumb_data_base64.startsWith('iVBORw0KGgo') ? 'image/png' : 'image/jpeg';
    const dataUrl = `data:${mimeType};base64,${thumb.thumb_data_base64}`;
    setCachedThumbnailDataUrl(thumb.file_id, dataUrl, thumbnailSize);
    return dataUrl;
  }
  return getThumbUrl(thumb.file_id, bustCache, thumbnailSize, fileVersion) || placeholder;
}

export function getRelativePath(path: string, basePath: string): string {
  if (!path || !basePath || !isWithinRootPath(path, basePath)) {
    return '';
  }
  const normalizedBasePath = basePath.replace(/[\\/]+$/, '');
  const relativeParts = path.slice(normalizedBasePath.length).split(separator).filter(Boolean);
  return relativeParts.join(' > ');
}

/// extract the name and the extension from a file name
export function extractFileName(fileName: string): { name: string; ext: string } {
  const idx = fileName.lastIndexOf('.');
  return idx <= 0
    ? { name: fileName, ext: '' }
    : { name: fileName.slice(0, idx), ext: fileName.slice(idx + 1) };
}

/// combine the name and the extension to a file name
export function combineFileName(name: string, ext: string): string {
  return ext ? `${name}.${ext}` : name;
}

/// shorten a filename while preserving its extension
export function shortenFilename(fileName: string, maxLength = 16): string {
  if (!fileName) {
    return '';
  }
  if (fileName.length <= maxLength) {
    return fileName;
  }

  const ellipsis = '…';
  const extIndex = fileName.lastIndexOf('.');
  const hasExt = extIndex !== -1;

  if (!hasExt) {
    const keep = maxLength - ellipsis.length;
    const front = Math.ceil(keep / 2);
    const back = Math.floor(keep / 2);
    return fileName.substring(0, front) + ellipsis + fileName.substring(fileName.length - back);
  }

  const name = fileName.substring(0, extIndex);
  const ext = fileName.substring(extIndex);

  const keep = maxLength - ext.length - ellipsis.length;
  if (keep <= 0) {
    return fileName.substring(0, maxLength - ellipsis.length) + ellipsis;
  }

  const front = Math.ceil(keep / 2);
  const back = Math.floor(keep / 2);
  return name.substring(0, front) + ellipsis + name.substring(name.length - back) + ext;
}

/// Strip trailing ellipsis markers from menu or launcher labels.
export function stripTrailingEllipsis(label: string): string {
  return String(label || '').replace(/(?:…|\.\.\.)+$/, '').trim();
}

/// Format the target label (single shortened filename or selected item count) for titles and subtitles.
export function formatSelectionTarget(
  t: (...args: any[]) => string,
  count: number,
  fileName?: string | null,
  maxLength = 40,
): string {
  if (count === 1) {
    const trimmedName = String(fileName || '').trim();
    return trimmedName ? shortenFilename(trimmedName, maxLength) : '';
  }
  if (count > 1) {
    return t('tag.selected_files', { count: count.toLocaleString() });
  }
  return '';
}

/// Format a dialog header with an action title and a secondary target subtitle.
export function formatSelectionDialogHeader(
  baseTitle: string,
  t: (...args: any[]) => string,
  count: number,
  fileName?: string | null,
  maxLength = 40,
): { title: string; subtitle: string } {
  return {
    title: stripTrailingEllipsis(baseTitle),
    subtitle: formatSelectionTarget(t, count, fileName, maxLength),
  };
}

/// Format a single-line window title with a single shortened filename or selected item count.
export function formatSelectionTitle(
  baseTitle: string,
  t: (...args: any[]) => string,
  count: number,
  fileName?: string | null,
  maxLength = 24,
): string {
  const { title, subtitle } = formatSelectionDialogHeader(baseTitle, t, count, fileName, maxLength);
  return subtitle ? `${title} - ${subtitle}` : title;
}

// validate the file or folder name
export const isValidFileName = (name: string) => {
  const invalidChars = /[\\/:*?"<>|]/;
  return !invalidChars.test(name);
};

// Function to select a folder
export async function openFolderDialog(title?: string) {
  const selected = await openDialog({
    title: title || 'Select a folder',
    directory: true,  // Enables folder selection
    multiple: false,  // Allows selecting only one folder
  });

  if (selected) {
    console.log('Selected folder:', selected);
    return selected;
  } else {
    console.log('No folder selected.');
  }
  return null;
}

// compare two strings in different languages
export function localeComp(lang: string, str1: string, str2: string) {
  const localeMap = {
    'zh': 'zh-Hans-CN', // chinese
    'en': 'en-US',      // english
  };

  const locale = localeMap[lang as keyof typeof localeMap] || 'en-US';
  if (locale === 'en-US') {
    return str1.localeCompare(str2, undefined, { numeric: true });
  } else {
    return str1.localeCompare(str2, locale, { numeric: true });
  }
};

// scroll to the folder
export function scrollToFolder(root: HTMLElement | null, folderPath: string, retries = 30) {
  if (!root?.isConnected) return;
  const folderElement = Array.from(root.querySelectorAll<HTMLElement>('[data-folder-path]'))
    .find((element) => element.dataset.folderPath === folderPath);
  if (folderElement) {
    folderElement.scrollIntoView({ block: 'center' });
  } else if (retries > 0) {
    requestAnimationFrame(() => scrollToFolder(root, folderPath, retries - 1));
  }
}

let originalMediaBaseUrl = '';

export async function initializeOriginalMedia() {
  originalMediaBaseUrl = await invoke<string>('original_media_base_url');
}

// get image file asset source url with version number
export function getAssetSrc(filePath: string, fileVersion = 0): string {
  if (!filePath || !originalMediaBaseUrl) return '';
  const uiStore = useUIStore();
  const localVersion = uiStore.getFileVersion(filePath);
  const assetUrl = `${originalMediaBaseUrl}${encodeURIComponent(filePath)}`;
  const params = new URLSearchParams();
  if (fileVersion > 0) params.set('v', String(fileVersion));
  if (localVersion > 0) params.set('u', String(localVersion));
  const query = params.toString();
  return query ? `${assetUrl}?${query}` : assetUrl;
}

// get country name from country code
export function getCountryName(cc: string, lang: string = 'en'): string {
  const normalized = String(cc || '').trim().toUpperCase();
  if (!normalized) return '';
  try {
    const regionNames = new Intl.DisplayNames([lang || 'en'], { type: 'region' });
    return regionNames.of(normalized) || normalized;
  } catch (e) {
    return normalized;
  }
}

// Each list owns its cursor lock so unmounting another list cannot release it.
const reorderCursorOwners = new Set<symbol>();
export function useReorderCursor() {
  const owner = Symbol('reorder');
  function setReorderDragging(dragging: boolean) {
    if (dragging) reorderCursorOwners.add(owner);
    else reorderCursorOwners.delete(owner);
    document.documentElement.classList.toggle('reorder-dragging', reorderCursorOwners.size > 0);
  }
  onBeforeUnmount(() => setReorderDragging(false));
  return setReorderDragging;
}
