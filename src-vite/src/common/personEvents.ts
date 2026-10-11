// Cross-component notification that the set of persons (or a person's faces)
// changed and any visible person list should refresh itself.
export const PERSONS_CHANGED = 'persons-changed';

export function notifyPersonsChanged() {
  window.dispatchEvent(new Event(PERSONS_CHANGED));
}

// A merge keeps the person that survives, so its id does not change and a person-filtered
// file list would keep showing the photos it had before. This tells such a list to reload.
export const PERSON_CONTENT_CHANGED = 'person-content-changed';

export function notifyPersonContentChanged() {
  window.dispatchEvent(new Event(PERSON_CONTENT_CHANGED));
}
