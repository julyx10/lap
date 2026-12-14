import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import ts from 'typescript';

const utilsSource = await fs.readFile(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
const sliceStart = utilsSource.indexOf('export function combineFileName');
const sliceEnd = utilsSource.indexOf('// validate the file or folder name');
assert.ok(sliceStart >= 0 && sliceEnd > sliceStart, 'helper block not found in utils.ts');

const compiled = ts.transpileModule(utilsSource.slice(sliceStart, sliceEnd), {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
}).outputText;

const mod = { exports: {} };
new Function('exports', 'module', compiled)(mod.exports, mod);
const {
  combineFileName,
  formatSelectionDialogHeader,
  formatSelectionTarget,
  formatSelectionTitle,
  shortenFilename,
  stripTrailingEllipsis,
} = mod.exports;

const mockT = (key, named) => {
  if (key === 'tag.selected_files') {
    return `${named.count} selected items`;
  }
  return key;
};

test('formatSelectionDialogHeader separates clean action title and target subtitle', () => {
  assert.deepEqual(
    formatSelectionDialogHeader('Edit Location', mockT, 1, 'abc.jpg'),
    { title: 'Edit Location', subtitle: 'abc.jpg' },
  );
  assert.deepEqual(
    formatSelectionDialogHeader('Edit Location', mockT, 2, 'abc.jpg'),
    { title: 'Edit Location', subtitle: '2 selected items' },
  );
  assert.deepEqual(
    formatSelectionDialogHeader('Taken Date…', mockT, 1, 'abc.jpg'),
    { title: 'Taken Date', subtitle: 'abc.jpg' },
  );
  assert.deepEqual(
    formatSelectionDialogHeader('Move to...', mockT, 1, combineFileName('photo', 'jpg')),
    { title: 'Move to', subtitle: 'photo.jpg' },
  );
  assert.deepEqual(
    formatSelectionDialogHeader('Rename file', mockT, 1, ''),
    { title: 'Rename file', subtitle: '' },
  );
  assert.equal(
    formatSelectionTarget(mockT, 1, 'very_long_holiday_picture_name_2026.jpeg', 20),
    shortenFilename('very_long_holiday_picture_name_2026.jpeg', 20),
  );
});

test('formatSelectionTitle formats single-line window titles consistently', () => {
  assert.equal(
    formatSelectionTitle('Collage', mockT, 1, 'abc.jpg'),
    'Collage - abc.jpg',
  );
  assert.equal(
    formatSelectionTitle('Collage', mockT, 2, 'abc.jpg'),
    'Collage - 2 selected items',
  );
  assert.equal(
    formatSelectionTitle('Collage', mockT, 0, ''),
    'Collage',
  );
  assert.equal(stripTrailingEllipsis('Backup...'), 'Backup');
  assert.equal(stripTrailingEllipsis('恢复...'), '恢复');
  assert.equal(stripTrailingEllipsis('Taken Date…'), 'Taken Date');
});

test('dialogs use action title + target subtitle while standalone windows keep single-line titles', async () => {
  const dialogFiles = [
    '../src/components/TaggingDialog.vue',
    '../src/components/AddToCollectionDialog.vue',
    '../src/components/EditCaptureMetadataDialog.vue',
    '../src/components/EditMetadataDialog.vue',
    '../src/components/RenameFileDialog.vue',
    '../src/components/BatchRenameDialog.vue',
    '../src/components/RefreshFileInfoDialog.vue',
    '../src/components/AlbumFolder.vue',
    '../src/components/Content.vue',
    '../src/views/ImageViewer.vue',
  ];

  for (const rel of dialogFiles) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes('formatSelectionDialogHeader('), `${rel} should use formatSelectionDialogHeader`);
    assert.ok(src.includes(':subtitle='), `${rel} should pass :subtitle to its dialog`);
    assert.ok(!src.includes('msgbox.move_to.title'), `${rel} should not use legacy Move '{source}' title`);
    assert.ok(!src.includes('msgbox.copy_to.title'), `${rel} should not use legacy Copy '{source}' title`);
  }

  const fileDeleteSrc = await fs.readFile(new URL('../src/components/FileDeleteDialog.vue', import.meta.url), 'utf8');
  assert.ok(!fileDeleteSrc.includes(':subtitle='), 'FileDeleteDialog.vue should not render a header subtitle');
  const albumFolderSrc = await fs.readFile(new URL('../src/components/AlbumFolder.vue', import.meta.url), 'utf8');
  assert.ok(!albumFolderSrc.includes('trashFolderDialogHeader'), 'AlbumFolder.vue folder-delete MessageBox should not render a header subtitle');

  for (const rel of ['../src/views/Montage.vue', '../src/views/ImageEditor.vue']) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes('formatSelectionTitle('), `${rel} should use formatSelectionTitle`);
  }

  for (const rel of ['../src/components/ModalDialog.vue', '../src/components/MessageBox.vue', '../src/components/MoveTo.vue']) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes('subtitle'), `${rel} should accept and forward subtitle`);
  }

  for (const rel of [
    '../src/components/ManageLibraries.vue',
    '../src/components/DedupSettings.vue',
    '../src/components/AlbumRelinkDialog.vue',
    '../src/components/BackupDialog.vue',
    '../src/components/ExternalAppsDialog.vue',
  ]) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes(':subtitle='), `${rel} should place its header description in :subtitle`);
  }
  for (const rel of ['../src/components/BackupDialog.vue', '../src/components/RestoreDialog.vue', '../src/views/Settings.vue']) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes('stripTrailingEllipsis('), `${rel} action button should strip launcher ellipsis`);
  }

  const appCss = await fs.readFile(new URL('../src/assets/app.css', import.meta.url), 'utf8');
  assert.ok(appCss.includes('.modal-dialog ::-webkit-scrollbar:vertical'), 'app.css should hide vertical scrollbars inside dialogs');
  assert.ok(appCss.includes('mask-image: linear-gradient(to bottom, #000 calc(100% - 1.25rem), transparent 100%)'), 'app.css should fade sidebar-panel and scroll-fade-bottom edges');
  for (const rel of ['../src/components/FileInfo.vue', '../src/components/SelectionPanel.vue']) {
    const src = await fs.readFile(new URL(rel, import.meta.url), 'utf8');
    assert.ok(src.includes('scroll-fade-bottom'), `${rel} should use scroll-fade-bottom`);
  }
});

test('dialog subtitle descriptions and UI hints end without trailing punctuation across all locales', async () => {
  const localesDir = new URL('../src/locales/', import.meta.url);
  const files = (await fs.readdir(localesDir)).filter(f => f.endsWith('.json')).sort();
  const checkedKeys = [
    'msgbox.manage_libraries.description',
    'info_panel.dedup.keep_rules.description',
    'info_panel.dedup.keep_rules.subfolders',
    'album.relink.hint',
    'settings.database.backup_select_hint',
    'settings.advanced.external_app.description',
    'settings.metadata.defaults_hint',
    'settings.metadata.auto_write_hint',
    'settings.metadata.import_hint',
    'file_info.camera_settings_hint',
  ];
  const get = (obj, path) => path.split('.').reduce((o, k) => o?.[k], obj);

  for (const file of files) {
    const data = JSON.parse(await fs.readFile(new URL(file, localesDir), 'utf8'));
    for (const key of checkedKeys) {
      const value = get(data, key);
      if (typeof value === 'string') {
        assert.ok(
          !/([.。:：…]|\.\.\.)$/.test(value.trim()),
          `${file} ${key} should not end with punctuation or ellipsis: ${JSON.stringify(value)}`,
        );
      }
    }
  }
});
