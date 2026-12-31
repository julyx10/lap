export type ActivityTaskStatus = 'running' | 'paused' | 'queued' | 'warning';

export interface ActivityTask {
  id: string;
  title: string;
  detail?: string;
  current?: number;
  total?: number;
  /** Optional explicit 0-100 progress percentage when counts are unavailable or byte-based. */
  percent?: number | null;
  /** Optional preformatted progress text (e.g. byte progress or warning counts). */
  progressText?: string;
  status: ActivityTaskStatus;
  /** Lower values appear higher in the popover stack. */
  priority?: number;
  /** Optional inline action button label displayed inside the popover row. */
  actionLabel?: string;
  /** Optional tooltip for the task row (e.g. full folder path). */
  tooltip?: string;
}

export interface ActivitySummary {
  count: number;
  hasRunning: boolean;
  hasWarning: boolean;
  pillText: string;
  tasks: ActivityTask[];
}

const STATUS_RANK: Record<ActivityTaskStatus, number> = {
  warning: 0,
  running: 1,
  paused: 2,
  queued: 3,
};

export function computeActivityPercent(task: Pick<ActivityTask, 'current' | 'total' | 'percent'>): number | null {
  if (task.percent != null && Number.isFinite(task.percent)) {
    return Math.max(0, Math.min(100, Math.round(task.percent)));
  }
  const total = Number(task.total);
  const current = Number(task.current);
  if (Number.isFinite(total) && total > 0 && Number.isFinite(current) && current >= 0) {
    return Math.max(0, Math.min(100, Math.round((current / total) * 100)));
  }
  return null;
}

export function formatActivityProgress(task: Pick<ActivityTask, 'current' | 'total' | 'percent' | 'progressText'>): string {
  if (task.progressText && task.progressText.trim().length > 0) {
    return task.progressText.trim();
  }
  const total = Number(task.total);
  const current = Number(task.current);
  const percent = computeActivityPercent(task);
  if (Number.isFinite(total) && total > 0 && Number.isFinite(current) && current >= 0) {
    return `${Math.floor(current).toLocaleString()} / ${Math.floor(total).toLocaleString()} (${percent ?? 0}%)`;
  }
  if (Number.isFinite(current) && current > 0) {
    return Math.floor(current).toLocaleString();
  }
  if (percent != null) {
    return `${percent}%`;
  }
  return '';
}

export function formatSingleActivitySummary(task: ActivityTask): string {
  const progress = formatActivityProgress(task);
  const parts = [task.title];
  if (task.detail && task.detail.trim().length > 0) {
    parts.push(task.detail.trim());
  }
  if (progress) {
    parts.push(progress);
  }
  return parts.join(' · ');
}

export function sortActivityTasks(tasks: ActivityTask[]): ActivityTask[] {
  return [...tasks].sort((a, b) => {
    const statusDiff = (STATUS_RANK[a.status] ?? 9) - (STATUS_RANK[b.status] ?? 9);
    if (statusDiff !== 0) return statusDiff;
    const priorityDiff = (a.priority ?? 100) - (b.priority ?? 100);
    if (priorityDiff !== 0) return priorityDiff;
    return a.id.localeCompare(b.id);
  });
}

export function summarizeActivityTasks(
  tasks: ActivityTask[],
  formatMultiLabel: (count: number) => string,
): ActivitySummary {
  const sorted = sortActivityTasks(tasks);
  const count = sorted.length;
  const hasRunning = sorted.some(task => task.status === 'running');
  const hasWarning = sorted.some(task => task.status === 'warning');
  let pillText = '';
  if (count === 1) {
    pillText = formatSingleActivitySummary(sorted[0]);
  } else if (count > 1) {
    pillText = formatMultiLabel(count);
  }
  return {
    count,
    hasRunning,
    hasWarning,
    pillText,
    tasks: sorted,
  };
}

export interface ActivityWaveState {
  active: boolean;
  done: number;
  total: number;
}

/**
 * Delays showing short-lived waves (such as instant cached thumbnail reads)
 * while publishing continuous progress once a wave exceeds `showDelayMs`.
 */
export function createDelayedWaveReporter(options: {
  showDelayMs?: number;
  onChange: (state: ActivityWaveState) => void;
  setTimer?: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clearTimer?: (id: ReturnType<typeof setTimeout>) => void;
}) {
  const showDelayMs = Math.max(0, options.showDelayMs ?? 250);
  const setTimer = options.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
  const clearTimer = options.clearTimer ?? ((id) => clearTimeout(id));
  let visible = false;
  let pendingTimer: ReturnType<typeof setTimeout> | null = null;
  let latest: ActivityWaveState = { active: false, done: 0, total: 0 };

  function cancelTimer() {
    if (pendingTimer != null) {
      clearTimer(pendingTimer);
      pendingTimer = null;
    }
  }

  return {
    update(state: ActivityWaveState) {
      latest = {
        active: Boolean(state.active && state.total > 0),
        done: Math.max(0, Number(state.done || 0)),
        total: Math.max(0, Number(state.total || 0)),
      };
      if (!latest.active) {
        cancelTimer();
        if (visible) {
          visible = false;
          options.onChange({ active: false, done: 0, total: 0 });
        }
        return;
      }
      if (visible) {
        options.onChange({ ...latest });
        return;
      }
      if (showDelayMs === 0) {
        visible = true;
        options.onChange({ ...latest });
        return;
      }
      if (pendingTimer == null) {
        pendingTimer = setTimer(() => {
          pendingTimer = null;
          if (!latest.active) return;
          visible = true;
          options.onChange({ ...latest });
        }, showDelayMs);
      }
    },
    dispose() {
      cancelTimer();
      if (visible) {
        visible = false;
        options.onChange({ active: false, done: 0, total: 0 });
      }
    },
  };
}
