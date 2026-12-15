// The startup heal pass scans every cataloged media file for a missing thumbnail row.
// Gaps are only ever created by catalog inserts, so re-running it on every launch costs
// ~311ms of a full anti-join on a healthy 109k-row library and finds nothing.
export const STARTUP_HEAL_INTERVAL_MS = 7 * 24 * 60 * 60 * 1000;

export function shouldHealAtStartup({ now, last }) {
  const previous = Number(last) || 0;
  if (!previous) return true;
  // A clock that moved backwards must not disable the heal permanently.
  return now < previous || now - previous > STARTUP_HEAL_INTERVAL_MS;
}
