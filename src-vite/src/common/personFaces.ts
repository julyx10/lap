/**
 * Face actions for one photo, offered by the file context menu while the People view is
 * filtering by a person: "not this person" (split), lock/unlock, and "set as person cover".
 *
 * The menu needs to know whether this photo holds a face of the browsed person - and
 * whether that face is locked - before it can offer (and label) the entries. That state
 * lives here, and the menus refresh it right before they open.
 */
import { ref } from 'vue';
import { getPersonFacesInFiles, setFacesLocked, splitPerson, setPersonCoverFromFile } from '@/common/api';
import { config, libConfig } from '@/common/config';
import { SIDEBAR } from '@/common/constants';
import { personDisplayName } from '@/common/displayNames';
import { useToast } from '@/common/toast';

type Translate = (key: string, named?: any) => string;

/** The person the content list is filtered by, or 0 outside the People view. */
export function contextPersonId(): number {
  if (config.main.sidebarIndex !== SIDEBAR.PERSON) return 0;
  return Number(libConfig.person?.id || 0);
}

export interface ContextFileFaces {
  personId: number;
  fileId: number;
  faceIds: number[];
  /** True when every one of those faces is locked, so the menu offers to unlock. */
  allLocked: boolean;
}

const contextFileFaces = ref<ContextFileFaces | null>(null);

/**
 * The cached faces for `fileId`, but only while they still describe what the menu is about
 * to show: the same file, the same person, and at least one face.
 */
export function contextFacesFor(fileId: number): ContextFileFaces | null {
  const state = contextFileFaces.value;
  if (!state) return null;
  if (state.fileId !== Number(fileId) || state.personId !== contextPersonId()) return null;
  return state.faceIds.length > 0 ? state : null;
}

/** Read the faces this person has in one photo, for the menu that is about to open. */
export async function refreshContextFileFaces(fileId: number) {
  const personId = contextPersonId();
  const file = Number(fileId);
  if (!(personId > 0) || !(file > 0)) {
    contextFileFaces.value = null;
    return;
  }

  const faces = await getPersonFacesInFiles(personId, [file]);
  const rows = Array.isArray(faces) ? faces : [];
  const faceIds = rows
    .map((face: any) => Number(face.id))
    .filter((id: number) => id > 0);
  contextFileFaces.value = {
    personId,
    fileId: file,
    faceIds,
    allLocked: faceIds.length > 0 && rows.every((face: any) => !!face.locked),
  };
}

export interface PersonFaceActionResult {
  /** The action changed something, so lists showing persons or faces should refresh. */
  done: boolean;
  /** The photo may have dropped out of the current list (a split changes who is on it). */
  reload: boolean;
}

/**
 * Run one of the menu's face actions on `fileId`.
 *
 * The faces and their lock state are read again here instead of trusting the menu's cached
 * state: between opening the menu and clicking an entry, a scan or another window may have
 * changed them, and acting on stale ids is exactly what the backend refuses to do.
 */
export async function runPersonFaceMenuAction(
  action: string,
  fileId: number,
  t: Translate,
): Promise<PersonFaceActionResult> {
  const toast = useToast();
  const personId = contextPersonId();
  const file = Number(fileId);
  const nothing = { done: false, reload: false };
  if (!(personId > 0) || !(file > 0)) return nothing;

  const faces = await getPersonFacesInFiles(personId, [file]);
  const rows = Array.isArray(faces) ? faces : [];
  const faceIds = rows.map((face: any) => Number(face.id)).filter((id: number) => id > 0);
  if (faceIds.length === 0) {
    toast.error(t('person.batch.no_faces', { name: personDisplayName(libConfig.person, t) }));
    return nothing;
  }

  if (action === 'face-not-this-person') {
    const result = await splitPerson(personId, faceIds);
    if (!result) {
      toast.error(t('person.split.failed'));
      return nothing;
    }
    toast.success(t('person.split.done'));
    return { done: true, reload: true };
  }

  if (action === 'face-toggle-lock') {
    const locked = !rows.every((face: any) => !!face.locked);
    const changed = await setFacesLocked(faceIds, locked);
    if (changed === null) {
      toast.error(t('person.lock.failed'));
      return nothing;
    }
    toast.success(t(locked ? 'person.batch.locked_done' : 'person.batch.unlocked_done', {
      count: faceIds.length.toLocaleString(),
    }));
    return { done: true, reload: false };
  }

  if (action === 'set-person-cover') {
    const cover = await setPersonCoverFromFile(personId, file);
    if (cover === null) {
      toast.error(t('person.cover.failed'));
      return nothing;
    }
    toast.success(t('person.cover.done'));
    // the sidebar shows the new thumbnail, the photo list itself does not change
    return { done: true, reload: false };
  }

  return nothing;
}
