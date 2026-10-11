// Cross-component notification that the set of persons (or a person's faces)
// changed and any visible person list should refresh itself.
export const PERSONS_CHANGED = 'persons-changed';

export function notifyPersonsChanged() {
  window.dispatchEvent(new Event(PERSONS_CHANGED));
}
