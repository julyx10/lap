export interface AlbumSubfolderEntry {
  name: string;
  has_subfolders: boolean;
}

export interface ExcludedFolderTreeNode {
  relPath: string;
  fsPath: string;
  name: string;
  depth: number;
  hasSubfolders: boolean;
  expanded: boolean;
  loading: boolean;
  excluded: boolean;
  inherited: boolean;
  unavailable: boolean;
}

/** Join a parent relative path and child folder name with canonical `/`. */
export function joinRelPath(parentRelPath: string, name: string): string {
  return parentRelPath ? `${parentRelPath}/${name}` : name;
}

/** Join an album root filesystem path and canonical relative folder path. */
export function joinFsPath(rootFsPath: string, relPath: string): string {
  if (!relPath) return rootFsPath;
  const sep = rootFsPath.includes('\\') && !rootFsPath.includes('/') ? '\\' : '/';
  const cleanRoot = rootFsPath === '/' || /^[A-Za-z]:[\\/]?$/.test(rootFsPath)
    ? rootFsPath
    : rootFsPath.replace(/[\\/]+$/, '');
  const prefix = cleanRoot.endsWith('/') || cleanRoot.endsWith('\\') ? cleanRoot : `${cleanRoot}${sep}`;
  return `${prefix}${relPath.split('/').join(sep)}`;
}

/** Check whether any strict ancestor of `relPath` is explicitly excluded. */
export function isCoveredByExcludedAncestor(relPath: string, excludedSet: ReadonlySet<string>): boolean {
  const parts = relPath.split('/');
  for (let i = 1; i < parts.length; i++) {
    if (excludedSet.has(parts.slice(0, i).join('/'))) return true;
  }
  return false;
}

/** Deduplicate, sort, and prune nested exclusions already covered by an excluded ancestor. */
export function normalizeExcludedFolders(paths: Iterable<string>): string[] {
  const unique = [...new Set(Array.from(paths).filter(Boolean))].sort();
  const kept = new Set<string>();
  return unique.filter((path) => {
    if (isCoveredByExcludedAncestor(path, kept)) return false;
    kept.add(path);
    return true;
  });
}

/** Collect strict ancestor relative paths ordered from shallowest to deepest. */
export function collectAncestorPaths(relPaths: Iterable<string>): string[] {
  const seen = new Set<string>();
  const ordered: string[] = [];
  for (const relPath of relPaths) {
    const parts = relPath.split('/').filter(Boolean);
    for (let i = 1; i < parts.length; i++) {
      const ancestor = parts.slice(0, i).join('/');
      if (!seen.has(ancestor)) {
        seen.add(ancestor);
        ordered.push(ancestor);
      }
    }
  }
  ordered.sort((a, b) => {
    const depthDiff = a.split('/').length - b.split('/').length;
    return depthDiff !== 0 ? depthDiff : (a < b ? -1 : a > b ? 1 : 0);
  });
  return ordered;
}

/**
 * Determine whether a saved exclusion path is unreachable from currently loaded folders
 * (e.g., missing from disk or parent failed to load), rather than merely sitting under
 * an existing collapsed directory.
 */
function isUnreachableInLoadedTree(
  relPath: string,
  childrenByParent: Readonly<Record<string, AlbumSubfolderEntry[]>>,
): boolean {
  const parts = relPath.split('/').filter(Boolean);
  let parentRel = '';
  for (const part of parts) {
    const entries = childrenByParent[parentRel];
    if (!entries) {
      // Root failed to load (parentRel === '') -> show saved exclusions at top level;
      // if a deeper parent simply has not been expanded yet, don't duplicate below root.
      return parentRel === '';
    }
    if (!entries.some((entry) => entry.name === part)) return true;
    parentRel = joinRelPath(parentRel, part);
  }
  return false;
}

/** Build the flattened visible tree rows for the AlbumEdit folder-exclusion list. */
export function buildVisibleExcludedFolderNodes(params: {
  rootFsPath: string;
  childrenByParent: Readonly<Record<string, AlbumSubfolderEntry[]>>;
  expandedPaths: ReadonlySet<string>;
  loadingPaths: ReadonlySet<string>;
  excludedPaths: readonly string[];
  searchQuery?: string;
}): ExcludedFolderTreeNode[] {
  const {
    rootFsPath,
    childrenByParent,
    expandedPaths,
    loadingPaths,
    excludedPaths,
    searchQuery = '',
  } = params;
  const excludedSet = new Set(excludedPaths);
  const query = searchQuery.trim().toLowerCase();
  const visibleLoaded = new Set<string>();
  const nodes: ExcludedFolderTreeNode[] = [];

  const visit = (parentRelPath: string, depth: number) => {
    const entries = childrenByParent[parentRelPath];
    if (!entries) return;
    for (const entry of entries) {
      const relPath = joinRelPath(parentRelPath, entry.name);
      visibleLoaded.add(relPath);
      const expanded = expandedPaths.has(relPath);
      const node: ExcludedFolderTreeNode = {
        relPath,
        fsPath: joinFsPath(rootFsPath, relPath),
        name: entry.name,
        depth,
        hasSubfolders: entry.has_subfolders,
        expanded,
        loading: loadingPaths.has(relPath),
        excluded: excludedSet.has(relPath),
        inherited: isCoveredByExcludedAncestor(relPath, excludedSet),
        unavailable: false,
      };
      if (!query || relPath.toLowerCase().includes(query) || entry.name.toLowerCase().includes(query)) {
        nodes.push(node);
      }
      if (expanded) visit(relPath, depth + 1);
    }
  };

  visit('', 0);

  // Append saved exclusions that cannot be shown via the loaded tree (e.g., deleted on disk,
  // offline root, or deep saved matches hidden under collapsed folders while searching).
  for (const relPath of [...new Set(excludedPaths)].sort()) {
    if (visibleLoaded.has(relPath)) continue;
    const unreachable = isUnreachableInLoadedTree(relPath, childrenByParent);
    if (!unreachable && !query) continue;
    if (query && !relPath.toLowerCase().includes(query)) continue;
    nodes.push({
      relPath,
      fsPath: joinFsPath(rootFsPath, relPath),
      name: relPath,
      depth: 0,
      hasSubfolders: false,
      expanded: false,
      loading: false,
      excluded: true,
      inherited: isCoveredByExcludedAncestor(relPath, excludedSet),
      unavailable: unreachable,
    });
  }

  return nodes;
}
