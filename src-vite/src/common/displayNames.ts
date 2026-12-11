/**
 * Names the backend generates for data the user did not name yet.
 *
 * They are stored in one language-neutral form (`Person 3`, `Default Library`) so that a
 * library stays readable no matter which language created it, and translated here for
 * display - which also fixes libraries that were filled before this existed.
 */

type Translate = (key: string, named?: any) => string;

/** Mirrors `t_common::AUTO_PERSON_NAME_PREFIX` on the Rust side. */
export const AUTO_PERSON_NAME_PREFIX = 'Person';
/** The name `t_config` gives the first library. */
export const DEFAULT_LIBRARY_NAME = 'Default Library';

const AUTO_PERSON_NAME = new RegExp(`^${AUTO_PERSON_NAME_PREFIX} (\\d+)$`);

/** The cluster number behind an auto-generated person name, or null for a real name. */
export function autoPersonNameIndex(name?: string | null): number | null {
  const match = AUTO_PERSON_NAME.exec(String(name ?? '').trim());
  return match ? Number(match[1]) : null;
}

/** The auto name of person `index`, as the stored (untranslated) form. */
export function autoPersonName(index: number): string {
  return `${AUTO_PERSON_NAME_PREFIX} ${index}`;
}

/** The auto name of person `index` in the current interface language. */
export function localizedAutoPersonName(index: number, t: Translate): string {
  return t('person.auto_name', { n: index });
}

/** A person's name for display: auto names are shown translated, real names as they are. */
export function personDisplayName(person: any, t: Translate): string {
  const index = autoPersonNameIndex(person?.name);
  if (index !== null) return localizedAutoPersonName(index, t);
  return String(person?.name ?? '').trim() || t('menu.person.unnamed');
}

/** A library's name for display: the untouched default is shown translated. */
export function libraryDisplayName(library: any, t: Translate): string {
  const name = String(library?.name ?? '').trim();
  if (name && name !== DEFAULT_LIBRARY_NAME) return name;
  return t('menu.library.default');
}

/**
 * Keep an untouched auto name in its stored form, so renaming a person to what is already
 * displayed does not write the translated text into the database.
 */
export function canonicalPersonName(name: string, index: number | null, t: Translate): string {
  if (index !== null && name.trim() === localizedAutoPersonName(index, t)) {
    return autoPersonName(index);
  }
  return name;
}

/** Same idea as {@link canonicalPersonName}, for the built-in default library. */
export function canonicalLibraryName(library: any, name: string, t: Translate): string {
  if (library?.name && String(library.name).trim() === DEFAULT_LIBRARY_NAME
      && name.trim() === t('menu.library.default')) {
    return DEFAULT_LIBRARY_NAME;
  }
  return name;
}
