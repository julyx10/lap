export interface SequenceGroupMeta {
  id: string;
  count: number;
  durationSec: number;
  fileIds: number[];
  files: any[];
}

const MIN_BURST_FRAMES = 3;
const MIN_TIMELAPSE_FRAMES = 5;
const MAX_BURST_GAP_SEC = 2;
const MAX_MEDIAN_INTERVAL_SEC = 3600; // 1 hour

function parseDirAndPrefixCounter(item: any): { dir: string; prefix: string; counter: number } | null {
  const filePath = String(item?.file_path || '');
  const name = String(item?.name || '');
  if (!name) return null;
  const dot = name.lastIndexOf('.');
  const stem = dot > 0 ? name.slice(0, dot) : name;
  const match = stem.match(/^(.*?)(\d+)$/);
  if (!match) return null;
  const prefix = match[1].toLowerCase();
  const counter = Number(match[2]);
  if (!Number.isSafeInteger(counter)) return null;

  const slash = Math.max(filePath.lastIndexOf('/'), filePath.lastIndexOf('\\'));
  const dir = slash > 0 ? filePath.slice(0, slash).toLowerCase() : String(item?.folder_id ?? '');
  return { dir, prefix, counter };
}

function median(values: number[]): number {
  if (!values.length) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0 ? (sorted[mid - 1] + sorted[mid]) / 2 : sorted[mid];
}

function splitRunByTimeSpacing(run: { item: any; counter: number; ts: number }[]): typeof run[] {
  const countDistinctCounters = (slice: typeof run) => new Set(slice.map((s) => s.counter)).size;
  if (countDistinctCounters(run) < MIN_BURST_FRAMES) return [];

  // 1. Extract rapid burst / exposure-bracket sub-runs (adjacent gap <= 2s, >= 3 distinct frames)
  //    and check remaining runs for regular-interval timelapse (>= 5 distinct frames, 0.6x..1.5x median).
  const isRegularTimelapse = (slice: typeof run): boolean => {
    if (countDistinctCounters(slice) < MIN_TIMELAPSE_FRAMES) return false;
    const gaps: number[] = [];
    for (let i = 1; i < slice.length; i++) {
      if (slice[i].counter === slice[i - 1].counter) continue;
      gaps.push(Math.max(0, slice[i].ts - slice[i - 1].ts));
    }
    const med = median(gaps);
    if (med <= MAX_BURST_GAP_SEC || med > MAX_MEDIAN_INTERVAL_SEC) return false;
    const minGap = med * 0.6;
    const maxGap = med * 1.5;
    return gaps.every((g) => g >= minGap && g <= maxGap);
  };

  // First try splitting by burst threshold (<= 2s); if a slice isn't a burst, test timelapse regularity.
  const segments: typeof run[] = [];
  const gaps: number[] = [];
  for (let i = 1; i < run.length; i++) {
    if (run[i].counter === run[i - 1].counter) continue;
    gaps.push(Math.max(0, run[i].ts - run[i - 1].ts));
  }
  const overallMed = median(gaps);
  if (overallMed > MAX_MEDIAN_INTERVAL_SEC) return [];

  // Split on any large discontinuity (> max(2, overallMed * 1.5))
  const splitGap = Math.max(MAX_BURST_GAP_SEC, overallMed * 1.5);
  let start = 0;
  const evaluateSlice = (slice: typeof run) => {
    // Check if the whole slice is a burst (all gaps <= 2s)
    const sliceGaps: number[] = [];
    for (let i = 1; i < slice.length; i++) {
      if (slice[i].counter === slice[i - 1].counter) continue;
      sliceGaps.push(Math.max(0, slice[i].ts - slice[i - 1].ts));
    }
    if (
      countDistinctCounters(slice) >= MIN_BURST_FRAMES
      && sliceGaps.every((g) => g <= MAX_BURST_GAP_SEC)
    ) {
      segments.push(slice);
      return;
    }
    if (isRegularTimelapse(slice)) {
      segments.push(slice);
      return;
    }
    // Otherwise, extract any embedded rapid burst sub-runs (<= 2s) inside this slice
    let bStart = 0;
    for (let i = 1; i < slice.length; i++) {
      if (slice[i].counter === slice[i - 1].counter) continue;
      if (Math.max(0, slice[i].ts - slice[i - 1].ts) > MAX_BURST_GAP_SEC) {
        const sub = slice.slice(bStart, i);
        if (countDistinctCounters(sub) >= MIN_BURST_FRAMES) segments.push(sub);
        bStart = i;
      }
    }
    const tail = slice.slice(bStart);
    if (countDistinctCounters(tail) >= MIN_BURST_FRAMES) segments.push(tail);
  };

  for (let i = 1; i < run.length; i++) {
    if (run[i].counter === run[i - 1].counter) continue;
    if (Math.max(0, run[i].ts - run[i - 1].ts) > splitGap) {
      evaluateSlice(run.slice(start, i));
      start = i;
    }
  }
  evaluateSlice(run.slice(start));
  return segments;
}

export function formatSequenceDuration(durationSec: number): string {
  const sec = Math.max(0, Math.round(durationSec));
  if (sec < 60) return `${sec}s`;
  const mins = Math.round(sec / 60);
  return `${mins}m`;
}

/**
 * Detect burst, exposure bracket, and timelapse sequences (3+ frames) by rule:
 * same folder + same filename prefix + continuous counter + consistent capture-time spacing.
 * Returns a collapsed list where each sequence is represented by its first frame with `_sequence`.
 */
function pickSequenceLeader<T extends Record<string, any>>(orderedFiles: T[]): T {
  let best = orderedFiles[0];
  let bestScore = -Infinity;
  for (const f of orderedFiles) {
    const culling = Number(f.culling_flag ?? f.cullingFlag ?? 0);
    const rating = Number(f.rating || 0);
    const fav = f.is_favorite ? 1 : 0;
    // Priority: Pick (1) > neutral (0) > Reject (2); then highest rating; then favorite; ties keep earliest frame
    const pickScore = culling === 1 ? 2 : (culling === 2 ? 0 : 1);
    const score = pickScore * 100 + rating * 10 + fav;
    if (score > bestScore) {
      bestScore = score;
      best = f;
    }
  }
  return best;
}

export function collapseSequences<T extends Record<string, any>>(files: T[]): T[] {
  if (!Array.isArray(files) || files.length < MIN_BURST_FRAMES) return files;

  const buckets = new Map<string, { item: T; counter: number; ts: number }[]>();
  for (const item of files) {
    if (!item || Number(item.id || 0) <= 0) continue;
    // Only group still images / RAW (skip videos)
    const fileType = Number(item.file_type || 1);
    if (fileType === 2) continue;
    // Require an actual EXIF/metadata shooting date (not just a modified_at fallback)
    if (!item.e_date_time?.trim()) continue;
    const ts = Number(item.taken_date || 0);
    if (!Number.isFinite(ts) || ts <= 0) continue;
    const parsed = parseDirAndPrefixCounter(item);
    if (!parsed) continue;
    const key = `${parsed.dir}\0${parsed.prefix}`;
    let list = buckets.get(key);
    if (!list) {
      list = [];
      buckets.set(key, list);
    }
    list.push({ item, counter: parsed.counter, ts });
  }

  const memberToLeaderId = new Map<number, number>();
  const leaderMeta = new Map<number, SequenceGroupMeta>();

  for (const [key, list] of buckets.entries()) {
    if (list.length < MIN_BURST_FRAMES) continue;
    list.sort((a, b) => a.counter - b.counter || a.ts - b.ts);

    // Split by continuous counter (+1)
    let start = 0;
    const flushRun = (end: number) => {
      if (end - start < MIN_BURST_FRAMES) return;
      const counterRun = list.slice(start, end);
      for (const seg of splitRunByTimeSpacing(counterRun)) {
        const orderedFiles = seg.map((s) => s.item);
        const fileIds = orderedFiles.map((f) => Number(f.id));
        const leaderItem = pickSequenceLeader(orderedFiles);
        const leaderId = Number(leaderItem.id);
        const durationSec = Math.max(0, seg[seg.length - 1].ts - seg[0].ts);
        leaderMeta.set(leaderId, {
          id: `${key}:${seg[0].counter}-${seg[seg.length - 1].counter}`,
          count: orderedFiles.length,
          durationSec,
          fileIds,
          files: orderedFiles,
        });
        for (const id of fileIds) {
          memberToLeaderId.set(id, leaderId);
        }
      }
    };

    for (let i = 1; i < list.length; i++) {
      const diff = list[i].counter - list[i - 1].counter;
      if (diff !== 0 && diff !== 1) {
        flushRun(i);
        start = i;
      }
    }
    flushRun(list.length);
  }

  if (leaderMeta.size === 0) return files;

  const emittedLeaders = new Set<number>();
  const result: T[] = [];
  for (const item of files) {
    const id = Number(item?.id || 0);
    const leaderId = memberToLeaderId.get(id);
    if (leaderId === undefined) {
      result.push(item);
      continue;
    }
    if (emittedLeaders.has(leaderId)) continue;
    emittedLeaders.add(leaderId);
    const meta = leaderMeta.get(leaderId)!;
    const leaderItem = meta.files.find((f) => Number(f.id) === leaderId) ?? meta.files[0];
    result.push({ ...leaderItem, _sequence: meta });
  }
  return result;
}
