import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import ts from 'typescript';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const modulePath = path.resolve(__dirname, '../src/common/excludedFoldersTree.ts');
const transpiled = ts.transpileModule(fs.readFileSync(modulePath, 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const tree = await import(`data:text/javascript;base64,${Buffer.from(transpiled).toString('base64')}`);

test('normalizes, sorts, and prunes redundant nested excluded paths', () => {
  assert.deepEqual(
    tree.normalizeExcludedFolders(['Trip/2024/RAW', 'Exports', 'Trip', 'Exports']),
    ['Exports', 'Trip'],
  );
  assert.deepEqual(
    tree.normalizeExcludedFolders(['Trip/2024/RAW', 'Trip/2024-old']),
    ['Trip/2024-old', 'Trip/2024/RAW'],
  );
  assert.deepEqual(
    tree.collectAncestorPaths(['Trip/2024/RAW', 'Exports', 'Trip/2024/JPG']),
    ['Trip', 'Trip/2024'],
  );
});

test('joins OS filesystem paths consistently for Unix and Windows roots', () => {
  assert.equal(tree.joinFsPath('/photos', 'Trip/2024/RAW'), '/photos/Trip/2024/RAW');
  assert.equal(tree.joinFsPath('/photos/', 'Exports'), '/photos/Exports');
  assert.equal(tree.joinFsPath('C:\\Photos', 'Trip/2024/RAW'), 'C:\\Photos\\Trip\\2024\\RAW');
});

test('builds expanded tree with inherited exclusion states and unavailable fallback rows', () => {
  const nodes = tree.buildVisibleExcludedFolderNodes({
    rootFsPath: '/photos',
    childrenByParent: {
      '': [
        { name: 'Exports', has_subfolders: false },
        { name: 'Trip', has_subfolders: true },
      ],
      Trip: [
        { name: '2024', has_subfolders: true },
      ],
      'Trip/2024': [
        { name: 'JPEG', has_subfolders: false },
        { name: 'RAW', has_subfolders: false },
      ],
    },
    expandedPaths: new Set(['Trip', 'Trip/2024']),
    loadingPaths: new Set(),
    excludedPaths: ['Trip/2024/RAW', 'Missing/Subfolder'],
  });

  assert.deepEqual(
    nodes.map((node) => ({
      relPath: node.relPath,
      depth: node.depth,
      excluded: node.excluded,
      inherited: node.inherited,
      unavailable: node.unavailable,
    })),
    [
      { relPath: 'Exports', depth: 0, excluded: false, inherited: false, unavailable: false },
      { relPath: 'Trip', depth: 0, excluded: false, inherited: false, unavailable: false },
      { relPath: 'Trip/2024', depth: 1, excluded: false, inherited: false, unavailable: false },
      { relPath: 'Trip/2024/JPEG', depth: 2, excluded: false, inherited: false, unavailable: false },
      { relPath: 'Trip/2024/RAW', depth: 2, excluded: true, inherited: false, unavailable: false },
      { relPath: 'Missing/Subfolder', depth: 0, excluded: true, inherited: false, unavailable: true },
    ],
  );

  // Excluding an ancestor marks visible descendants as inherited without duplicating them.
  const inheritedNodes = tree.buildVisibleExcludedFolderNodes({
    rootFsPath: '/photos',
    childrenByParent: {
      '': [{ name: 'Trip', has_subfolders: true }],
      Trip: [{ name: '2024', has_subfolders: true }],
      'Trip/2024': [{ name: 'RAW', has_subfolders: false }],
    },
    expandedPaths: new Set(['Trip', 'Trip/2024']),
    loadingPaths: new Set(),
    excludedPaths: ['Trip', 'Trip/2024/RAW'],
  });
  const rawNode = inheritedNodes.find((n) => n.relPath === 'Trip/2024/RAW');
  assert.equal(rawNode?.excluded, true);
  assert.equal(rawNode?.inherited, true);
});

test('search query filters loaded nodes and reveals collapsed saved exclusions', () => {
  const nodes = tree.buildVisibleExcludedFolderNodes({
    rootFsPath: '/photos',
    childrenByParent: {
      '': [{ name: 'Trip', has_subfolders: true }],
    },
    expandedPaths: new Set(),
    loadingPaths: new Set(),
    excludedPaths: ['Trip/2024/RAW'],
    searchQuery: 'raw',
  });
  assert.deepEqual(nodes.map((n) => n.relPath), ['Trip/2024/RAW']);
  assert.equal(nodes[0].unavailable, false);
});
