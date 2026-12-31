import { defineStore } from 'pinia';
import { sortActivityTasks, type ActivityTask } from '@/common/activityCenter';

const actionHandlers = new Map<string, () => void>();

export const useActivityStore = defineStore('activity', {
  state: () => ({
    tasks: {} as Record<string, ActivityTask>,
  }),
  getters: {
    activeTasks(state): ActivityTask[] {
      return sortActivityTasks(Object.values(state.tasks));
    },
  },
  actions: {
    upsertTask(task: ActivityTask, onAction?: () => void) {
      this.tasks[task.id] = { ...task };
      if (onAction) {
        actionHandlers.set(task.id, onAction);
      } else if (!task.actionLabel) {
        actionHandlers.delete(task.id);
      }
    },
    removeTask(id: string) {
      delete this.tasks[id];
      actionHandlers.delete(id);
    },
    clearByPrefix(prefix: string) {
      for (const id of Object.keys(this.tasks)) {
        if (id.startsWith(prefix)) {
          delete this.tasks[id];
          actionHandlers.delete(id);
        }
      }
    },
    clearAll() {
      this.tasks = {};
      actionHandlers.clear();
    },
    triggerTaskAction(id: string) {
      actionHandlers.get(id)?.();
    },
  },
});
