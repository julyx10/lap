import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(
  new URL("../src/common/fileActions.ts", import.meta.url),
  "utf8",
);
const exports = {};
const stubs = {
  "@/common/api": {
    renameFile: async (id, path, name) => `${path}#${id}#${name}`,
    checkFileAccessibility: async (path) => path !== "/offline.jpg",
    copyImages: async (paths) => paths.length,
    revealPath: (path) => { globalThis.__revealedPath = path; },
  },
  "@/common/availability": {
    isOriginalStorageUnavailable: (file) => file?.cloud_only === true,
  },
  "@/common/utils": {
    combineFileName: (name, extension) => extension ? `${name}.${extension}` : name,
    getClipboardItemPaths: (file, groupRawPairs) => groupRawPairs && file.media_subtype === "raw_jpeg_pair"
      ? [file.file_path, file.live_photo_video_path]
      : [file.file_path],
    copyFilePaths: async (files) => files.length,
  },
};
new Function(
  "exports",
  "require",
  ts.transpile(source, {
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.CommonJS,
  }),
)(exports, id => {
  if (!(id in stubs)) throw new Error(`Unexpected import: ${id}`);
  return stubs[id];
});
const {
  dispatchFileAction,
  getMediaKind,
  resolveExternalAppTarget,
  getClipboardFilePaths,
  renameSingleFile,
  buildFileDeleteTargets,
  shouldConfirmDelete,
  getDeleteFailureMessage,
  countDeleteTargets,
  countRawPairTargets,
  countSingleTargets,
  rawPairCompanionFormat,
  copyFilesToClipboard,
  copyFilePathsForFiles,
  revealFile,
  isOriginalUnavailableActionError,
} = exports;

function harness() {
  const calls = [];
  const hooks = {
    calls,
    run: (handler) => calls.push(["run", handler]),
    onRating: (rating) => calls.push(["rating", rating]),
    onCulling: (flag) => calls.push(["culling", flag]),
    onExternalApp: (appId) => calls.push(["external", appId]),
    onManageExternalApps: () => calls.push(["manage-external"]),
  };
  return hooks;
}

test("rating actions are parsed without invoking a menu handler", () => {
  const hooks = harness();
  const handler = () => {};
  assert.equal(dispatchFileAction("rating-4", { "rating-4": handler }, hooks), true);
  assert.deepEqual(hooks.calls, [["rating", 4]]);
});

test("culling actions map to their flags", () => {
  const hooks = harness();
  dispatchFileAction("culling-pick", {}, hooks);
  dispatchFileAction("culling-reject", {}, hooks);
  dispatchFileAction("culling-unreviewed", {}, hooks);
  assert.deepEqual(hooks.calls, [["culling", 1], ["culling", 2], ["culling", 0]]);
});

test("external-app actions keep their app id", () => {
  const hooks = harness();
  dispatchFileAction("open-external-app:preview", {}, hooks);
  assert.deepEqual(hooks.calls, [["external", "preview"]]);
});

test("menu handlers go through the caller's unsaved-changes guard", () => {
  const hooks = harness();
  let ran = false;
  const handler = () => { ran = true; };
  assert.equal(dispatchFileAction("rename", { rename: handler }, hooks), true);
  assert.equal(ran, false, "handler must not run before the guard");
  assert.equal(hooks.calls.length, 1);
  assert.deepEqual(hooks.calls[0][0], "run");
  assert.equal(typeof hooks.calls[0][1], "function");
});

test("unknown actions are ignored", () => {
  const hooks = harness();
  assert.equal(dispatchFileAction("not-an-action", {}, hooks), false);
  assert.deepEqual(hooks.calls, []);
});

const lookup = {
  externalAppsFor: (kind) => kind === "image" ? [{ id: "preview", path: "/Preview" }] : [],
  defaultExternalApp: (kind) => kind === "image" ? { path: "/Default" } : null,
};

test("media kind distinguishes image, video and mixed selections", () => {
  assert.equal(getMediaKind([{ file_type: 1 }, { file_type: 3 }]), "image");
  assert.equal(getMediaKind([{ file_type: 2 }]), "video");
  assert.equal(getMediaKind([{ file_type: 1 }, { file_type: 2 }]), "mixed");
  assert.equal(getMediaKind([]), "empty");
});

test("external app resolves the requested app id", () => {
  assert.deepEqual(
    resolveExternalAppTarget([{ file_type: 1, file_path: "/a.jpg" }], "preview", lookup),
    { kind: "image", appPath: "/Preview", paths: ["/a.jpg"] },
  );
});

test("external app falls back to the default app", () => {
  assert.deepEqual(
    resolveExternalAppTarget([{ file_type: 1, file_path: "/a.jpg" }], undefined, lookup),
    { kind: "image", appPath: "/Default", paths: ["/a.jpg"] },
  );
});

test("missing app and mixed selections are reported without throwing", () => {
  assert.deepEqual(
    resolveExternalAppTarget([{ file_type: 2, file_path: "/a.mp4" }], undefined, lookup),
    { kind: "no-app" },
  );
  assert.deepEqual(
    resolveExternalAppTarget([{ file_type: 1 }, { file_type: 2 }], undefined, lookup),
    { kind: "mixed" },
  );
});

test("clipboard paths de-duplicate RAW/JPEG companions", () => {
  assert.deepEqual(
    getClipboardFilePaths([
      { file_path: "/a.RAW", live_photo_video_path: "/a.JPG", media_subtype: "raw_jpeg_pair" },
      { file_path: "/b.JPG", media_subtype: "single" },
    ], true, 10),
    { paths: ["/a.RAW", "/a.JPG", "/b.JPG"], filesOnly: true },
  );
});

test("clipboard paths honor the item limit", () => {
  assert.deepEqual(
    getClipboardFilePaths([
      { file_path: "/a.jpg", media_subtype: "single" },
      { file_path: "/b.jpg", media_subtype: "single" },
    ], false, 1),
    { paths: ["/a.jpg"], filesOnly: false },
  );
});

test("renameSingleFile combines the extension and returns the new path", async () => {
  assert.deepEqual(
    await renameSingleFile({ id: 7, name: "old.jpg", file_path: "/old.jpg" }, "new", "jpg"),
    { fileName: "new.jpg", filePath: "/old.jpg#7#new.jpg", unchanged: false },
  );
});

test("delete targets preserve RAW/JPEG companions", () => {
  const [target] = buildFileDeleteTargets([
    { id: 1, name: "a.RAW", file_path: "/a.RAW", media_subtype: "raw_jpeg_pair",
      live_photo_video_id: 2, live_photo_video_path: "/a.JPG" },
  ], true);
  assert.equal(target.rawPair, true);
  assert.deepEqual(target.companion, { id: 2, file_path: "/a.JPG" });
});

const plan = (files) => ({ libraryId: "lib", requestId: 1, files });

test("single unpaired files do not require confirmation", () => {
  assert.equal(shouldConfirmDelete(plan([{ id: 1, rawPair: false }]), false), false);
});

test("permanent deletion always requires confirmation", () => {
  assert.equal(shouldConfirmDelete(plan([{ id: 1, rawPair: false }]), true), true);
});

test("paired files require confirmation and count both components", () => {
  const paired = plan([{ id: 1, rawPair: true, companion: { id: 2, file_path: "/x.JPG" } }]);
  assert.equal(shouldConfirmDelete(paired, false), true);
  assert.equal(countDeleteTargets(paired, "both"), 2);
  assert.equal(countDeleteTargets(paired, "raw"), 1);
  assert.equal(countRawPairTargets(paired), 1);
  assert.equal(countSingleTargets(paired), 0);
  assert.equal(rawPairCompanionFormat(paired), "JPEG");
});

test("empty plans are safe", () => {
  assert.equal(countDeleteTargets(null, "both"), 0);
  assert.equal(countRawPairTargets(null), 0);
  assert.equal(countSingleTargets(null), 0);
  assert.equal(rawPairCompanionFormat(null), "");
});

test("copyFilesToClipboard copies available files", async () => {
  const result = await copyFilesToClipboard([{ file_path: "/a.jpg", media_subtype: "single" }], {
    groupRawJpegPairs: false,
  });
  assert.equal(result.copiedCount, 1);
  assert.equal(result.offline, false);
  assert.equal(result.cancelled, false);
});

test("copyFilesToClipboard reports unavailable originals", async () => {
  const result = await copyFilesToClipboard([{ file_path: "/a.jpg", cloud_only: true }], {
    groupRawJpegPairs: false,
  });
  assert.equal(result.offline, true);
  assert.equal(result.copiedCount, 0);
});

test("copyFilesToClipboard stops when a path is inaccessible", async () => {
  const result = await copyFilesToClipboard([{ file_path: "/offline.jpg", media_subtype: "single" }], {
    groupRawJpegPairs: false,
  });
  assert.equal(result.offline, true);
  assert.equal(result.copiedCount, 0);
});

test("copyFilePathsForFiles delegates to the clipboard path API", async () => {
  assert.equal(await copyFilePathsForFiles([{ file_path: "/a.jpg" }], false), 1);
});

test("revealFile reveals the file path", () => {
  assert.equal(revealFile({ file_path: "/a.jpg" }), true);
  assert.equal(globalThis.__revealedPath, "/a.jpg");
});

test("original_unavailable errors are recognized for offline UI", () => {
  assert.equal(isOriginalUnavailableActionError("original_unavailable: /a.jpg"), true);
  assert.equal(isOriginalUnavailableActionError("other error"), false);
});

test("trash failure reports the count and shortcut without offering a destructive retry", () => {
  const t = (key, value) => `${key}:${typeof value === "object" ? value.shortcut : value}`;
  assert.equal(getDeleteFailureMessage(t, 2, false, "Shift+Del"),
    "msgbox.raw_pair_delete.failed:2\nmsgbox.trash_failed.hint:Shift+Del");
  assert.equal(getDeleteFailureMessage(t, 1, true, "Shift+Del"), "msgbox.raw_pair_delete.failed:1");
  assert.equal(getDeleteFailureMessage(t, 0, false, "Shift+Del"),
    "msgbox.move_to_trash.files_error:undefined\nmsgbox.trash_failed.hint:Shift+Del");
  assert.equal(getDeleteFailureMessage(t, 0, true, "Shift+Del"),
    "msgbox.permanent_delete.files_error:undefined");
});

const contentSource = await readFile(new URL("../src/components/Content.vue", import.meta.url), "utf8");
function contentFunction(name, next) {
  const start = contentSource.indexOf(`async function ${name}`);
  return contentSource.slice(start, contentSource.indexOf(next, start));
}

test("file transfer progress is delayed, counts settled items and clears on failure", async () => {
  const progress = { value: null };
  let timer;
  const run = new Function("fileTransferProgress", "setTimeout", "clearTimeout",
    ts.transpile(`let fileTransferTimer; ${contentFunction("withFileTransferProgress", "const fileImportTarget")}
return withFileTransferProgress;`,
      { target: ts.ScriptTarget.ES2022 }),
  )(progress, (callback, delay) => { timer = { callback, delay }; return timer; }, id => { id.cleared = true; });
  await run(false, "/destination", 1, async advance => {
    assert.equal(progress.value.visible, false);
    advance();
  });
  assert.equal(timer.cleared, true);
  assert.equal(progress.value.visible, false);
  assert.equal(progress.value.total, 0);

  const failure = new Error("transfer failed");
  await assert.rejects(run(true, "/destination", 2, async advance => {
    assert.equal(timer.delay, 700);
    timer.callback();
    assert.equal(progress.value.visible, true);
    advance();
    assert.equal(progress.value.processed, 1);
    throw failure;
  }), failure);
  assert.equal(timer.cleared, true);
  assert.equal(progress.value.visible, false);
  assert.equal(progress.value.total, 0);
});

test("transfer progress counts failures without overlapping matching destinations", async () => {
  const run = new Function(ts.transpile(
    `const FILE_OPERATION_CONCURRENCY = 8; ${contentFunction("runWithConcurrency", "// quick view")}
return runWithKeyedConcurrency;`,
    { target: ts.ScriptTarget.ES2022 }),
  )();
  const active = new Set();
  let settled = 0;
  const results = await run(["a", "b", "a"], key => key, async key => {
    assert.equal(active.has(key), false);
    active.add(key);
    await Promise.resolve();
    active.delete(key);
    if (key === "b") throw new Error("copy failed");
    return key;
  }, 8, () => { settled++; });
  assert.equal(settled, 3);
  assert.deepEqual(results.map(result => result.status), ["fulfilled", "rejected", "fulfilled"]);
});


test("transfer guard blocks repeat clicks from preflight through final refresh", async () => {
  const busy = { value: false };
  const run = new Function("isFileActionBusy", ts.transpile(
    `${contentFunction("withFileTransferAction", "async function withFileTransferProgress")}
return withFileTransferAction;`,
    { target: ts.ScriptTarget.ES2022 }),
  )(busy);
  let finishPreflight, finishRefresh;
  const preflight = new Promise(resolve => { finishPreflight = resolve; });
  const refresh = new Promise(resolve => { finishRefresh = resolve; });
  let repeated = false;
  const first = run(async () => { await preflight; await refresh; });
  assert.equal(busy.value, true);
  await run(async () => { repeated = true; });
  finishPreflight();
  await Promise.resolve();
  assert.equal(busy.value, true);
  await run(async () => { repeated = true; });
  assert.equal(repeated, false);
  finishRefresh();
  await first;
  assert.equal(busy.value, false);
  await assert.rejects(run(async () => { throw new Error("preflight failed"); }), /preflight failed/);
  assert.equal(busy.value, false);
  await run(async () => { repeated = true; });
  assert.equal(repeated, true);
});

test("progress cleanup only clears the timer owned by that operation", async () => {
  const progress = { value: null };
  const timers = [];
  const run = new Function("fileTransferProgress", "setTimeout", "clearTimeout",
    ts.transpile(`let fileTransferTimer; ${contentFunction("withFileTransferProgress", "const fileImportTarget")}
return withFileTransferProgress;`,
      { target: ts.ScriptTarget.ES2022 }),
  )(progress, callback => {
    const timer = { callback, cleared: false };
    timers.push(timer);
    return timer;
  }, timer => { timer.cleared = true; });
  let finishFirst, finishSecond;
  const first = run(false, "/first", 1, () => new Promise(resolve => { finishFirst = resolve; }));
  const second = run(true, "/second", 1, () => new Promise(resolve => { finishSecond = resolve; }));
  finishFirst();
  await first;
  assert.equal(timers[0].cleared, true);
  assert.equal(timers[1].cleared, false);
  timers[1].callback();
  assert.equal(progress.value.visible, true);
  assert.equal(progress.value.target, "/second");
  finishSecond();
  await second;
  assert.equal(timers[1].cleared, true);
});

test("MoveTo ignores submit and dismiss actions while loading", async () => {
  const source = await readFile(new URL("../src/components/MoveTo.vue", import.meta.url), "utf8");
  const handlers = source.slice(source.indexOf("const clickOk ="), source.indexOf("defineExpose"));
  const props = { isLoading: true };
  const events = [];
  const { clickOk, clickCancel } = new Function("props", "libConfig", "creatingFolder", "renamingFolder", "emit",
    `${handlers}; return { clickOk, clickCancel };`,
  )(props, { destFolder: { albumId: 1, selected: false } }, { value: false }, { value: false }, event => events.push(event));
  clickOk();
  clickCancel();
  assert.deepEqual(events, []);
  props.isLoading = false;
  clickOk();
  clickCancel();
  assert.deepEqual(events, ["ok", "cancel"]);
});


test("trash failure closes normal deletion without removing files or changing deletion mode", async () => {
  const files = [{ id: 1, file_path: "/a.jpg" }];
  const mode = { value: false };
  const errors = [];
  const calls = [];
  let closed = 0;
  const deps = {
    deletePermanently: mode, libConfig: { _libraryId: "library" },
    currentContentRequestId: 1, pendingScopeSelectionChange: false, contentQueryRefreshPending: false,
    selectedItemIndex: { value: 0 }, fileList: { value: files }, isRealFileItem: Boolean,
    rawPairDeleteScope: { value: "both" },
    batchDeleteFiles: async (...args) => {
      calls.push(args);
      return { deletedFileIds: [], failedCount: 1, trashFailedFileIds: [1] };
    },
    toast: { error: message => errors.push(message) },
    getDeleteFilesErrorMessage: (permanent, count) => getDeleteFailureMessage((key, n) => `${key}:${n}`, count, permanent, "Shift+Del"),
    closeTrashMsgbox: () => closed++,
  };
  const run = new Function(...Object.keys(deps), ts.transpile(
    `${contentFunction("executeFileDeletion", "const handleTrashMsgboxOk")} return executeFileDeletion;`,
    { target: ts.ScriptTarget.ES2022 },
  ))(...Object.values(deps));
  await run({ files, libraryId: "library", requestId: 1 });
  assert.equal(calls.length, 1);
  assert.equal(calls[0][1], false);
  assert.equal(mode.value, false);
  assert.equal(files.length, 1);
  assert.equal(closed, 1);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /failed:1/);
});

test("viewer reports only successful deletions and never escalates failed trash to permanent deletion", async () => {
  const viewer = await readFile(new URL("../src/views/ImageViewer.vue", import.meta.url), "utf8");
  const start = viewer.indexOf("async function confirmDelete()");
  const body = viewer.slice(start, viewer.indexOf("function clickRename", start));
  for (const scenario of [
    { deletedIds: [] }, { deletedIds: [2] }, { deletedIds: [], empty: true },
    { deletedIds: [], error: true }, { deletedIds: [], empty: true, permanent: true },
    { deletedIds: [], error: true, permanent: true },
  ]) {
    const { deletedIds } = scenario;
    const calls = [], events = [], errors = [];
    const mode = { value: !!scenario.permanent }, visible = { value: true }, busy = { value: false };
    const plan = { value: { libraryId: "library", files: [{ id: 1, file_path: "/a.jpg" }, { id: 2, file_path: "/b.jpg" }] } };
    const deps = {
      deletePlan: plan, isDeleting: busy, deletePermanently: mode, showDeleteDialog: visible,
      rawPairScope: { value: "both" }, isCompareModeSession: { value: false }, fileCount: { value: 2 },
      batchDeleteFiles: async (...args) => {
        calls.push(args);
        if (scenario.error) throw new Error("trash unavailable");
        return scenario.empty ? null : { deletedFileIds: deletedIds, failedCount: 1, trashFailedFileIds: [1] };
      },
      emit: (...args) => events.push(args), toast: { error: message => errors.push(message) },
      t: (key, n) => `${key}:${n}`, getDeleteFailureMessage,
      getShortcutLabel: () => "Shift+Del", shortcutPlatform: "windows",
      isOriginalUnavailableActionError,
    };
    const run = new Function(...Object.keys(deps), ts.transpile(`${body} return confirmDelete;`,
      { target: ts.ScriptTarget.ES2022 }))(...Object.values(deps));
    await run();
    assert.equal(calls.length, 1);
    assert.equal(calls[0][1], !!scenario.permanent);
    assert.equal(mode.value, !!scenario.permanent);
    if (!scenario.empty && !scenario.error) {
      assert.equal(visible.value, false);
      assert.equal(plan.value, null);
    }
    assert.equal(busy.value, false);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].includes("msgbox.trash_failed.hint"), !scenario.permanent);
    if (scenario.permanent) assert.match(errors[0], /msgbox.permanent_delete.files_error/);
    assert.deepEqual(events.map(([, event]) => event.fileIds), deletedIds.length ? [deletedIds] : []);
  }
});


test("selected and bulk dedup trash failures close without starting permanent deletion", async () => {
  for (const [bulk, failedCount] of [[false, 1], [true, 1], [false, 0]]) {
    const name = bulk ? "onTrashAllDuplicates" : "onTrashDedupFiles";
    const start = contentSource.indexOf(`const ${name} = async`);
    const end = contentSource.indexOf(bulk ? "function removeDeletedRows" : "// remove an file item", start);
    const errors = [], calls = [];
    const mode = { value: false };
    const files = [{ id: 1, file_path: "/a.jpg", isSelected: true }];
    const selected = new Set([1]);
    let closed = 0;
    const deps = {
      deletePermanently: mode, libConfig: { _libraryId: "library" },
      dedupDeletePreview: { value: { token: "plan" } },
      dedupDeleteFileIds: { value: [1] }, dedupTrashGroupKey: { value: "1" },
      isDedupPanelOpen: { value: true }, fileList: { value: files }, selectedFileIds: selected,
      currentContentRequestId: 1,
      dedupDelete: async args => {
        calls.push(args);
        return { deletedFileIds: [], deletedCount: 0, failedCount, trashFailedFileIds: failedCount ? [1] : [] };
      },
      toast: { error: message => errors.push(message) },
      getDeleteFilesErrorMessage: (permanent, count) => getDeleteFailureMessage((key, n) => `${key}:${n}`, count, permanent, "Shift+Del"),
      closeTrashMsgbox: () => closed++,
    };
    const run = new Function(...Object.keys(deps), ts.transpile(
      `${contentSource.slice(start, end)} return ${name};`, { target: ts.ScriptTarget.ES2022 },
    ))(...Object.values(deps));
    await run();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].permanently, false);
    assert.equal(mode.value, false);
    assert.equal(closed, 1);
    assert.equal(errors.length, 1);
    assert.match(errors[0], failedCount ? /failed:1/ : /move_to_trash.files_error/);
    assert.equal(files[0].isSelected, true);
    assert.equal(selected.has(1), true);
  }
});


test("dedup preview failure reports a loading error without a permanent-delete hint", async () => {
  const start = contentSource.indexOf("const openDedupTrashMsgbox = async");
  const end = contentSource.indexOf("const closeTrashMsgbox", start);
  const messages = [];
  const deps = {
    dedupDeletePreviewRequest: 0,
    showTrashMsgbox: { value: false }, isTrashDeleting: { value: false },
    libConfig: { _libraryId: "library" }, similarScanKey: { value: "scan" },
    isDedupPanelOpen: { value: true },
    dedupDelete: async options => {
      assert.equal(options.preview, true);
      throw new Error("preview unavailable");
    },
    t: key => key, toast: { error: message => messages.push(message) },
    console: { error() {} },
  };
  const run = new Function(...Object.keys(deps), ts.transpile(
    `${contentSource.slice(start, end)} return openDedupTrashMsgbox;`,
    { target: ts.ScriptTarget.ES2022 },
  ))(...Object.values(deps));
  await run("1", [1]);
  assert.deepEqual(messages, ["info_panel.selection_load_failed"]);
});

test("Option/Alt switches Move to trash menu items to permanent Delete when trash is default", async () => {
  const [contextMenuSource, fileMenuSource, imageViewerSource, albumFolderSource] = await Promise.all([
    readFile(new URL("../src/components/ContextMenu.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/common/fileMenu.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/views/ImageViewer.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/components/AlbumFolder.vue", import.meta.url), "utf8"),
  ]);

  assert.match(contextMenuSource, /const isAltPressed = ref\(false\)/);
  assert.match(contextMenuSource, /useAlternate && item\.alternate/);
  assert.match(fileMenuSource, /alternate: config\.settings\.fileDeleteBehavior === 'permanent' \? undefined : \{/);
  assert.match(fileMenuSource, /label: translate\('menu\.file\.delete'\)/);
  assert.match(fileMenuSource, /action: createAction\('delete-permanently'\)/);
  assert.match(contentSource, /'delete-permanently': \(\) => openFileDeletion\('permanent'\)/);
  assert.match(imageViewerSource, /case 'delete-permanently':\s*requestDelete\(pane, true\);/);
  assert.match(albumFolderSource, /alternate: config\.settings\.fileDeleteBehavior === 'permanent' \? undefined : \{/);
  assert.match(albumFolderSource, /startDeleteFolder\(folder, true\)/);
});
