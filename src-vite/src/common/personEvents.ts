// Cross-component notification that the set of persons (or a person's faces)
// changed and any visible person list should refresh itself.
export const PERSONS_CHANGED = 'persons-changed';

export function notifyPersonsChanged() {
  window.dispatchEvent(new Event(PERSONS_CHANGED));
}

// A merge can fold faces into the very person a list is filtered by, without changing its
// id - nothing else would tell that list to load again. Dispatching this makes it reload.
export const PERSON_CONTENT_CHANGED = 'person-content-changed';

export function notifyPersonContentChanged() {
  window.dispatchEvent(new Event(PERSON_CONTENT_CHANGED));
}
