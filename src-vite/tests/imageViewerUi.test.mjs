import test from "node:test";
import assert from "node:assert/strict";
import ts from "typescript";
import { computed, reactive, ref } from "vue";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("MediaViewer forwards image context menus to ImageViewer in viewer mode", async () => {
  const source = await read("../src/components/MediaViewer.vue");
  assert.match(source, /'context-menu'/);
  assert.match(source, /emit\('context-menu', e\)/);
  assert.match(source, /props\.mode === 2/);
});

test("ImageViewer listens for context menus from every MediaViewer pane", async () => {
  const source = await read("../src/views/ImageViewer.vue");
  const listeners = [...source.matchAll(/@context-menu="openPaneContextMenu\(/g)];
  assert.ok(listeners.length >= 2, "normal and split MediaViewer must both forward context menus");
});

test("viewer dialogs persist their positions with stable keys", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const rename = await read("../src/components/RenameFileDialog.vue");
  const remove = await read("../src/components/FileDeleteDialog.vue");
  assert.match(viewer, /position-key="edit-tag"/);
  assert.match(viewer, /position-key="edit-collection"/);
  assert.match(rename, /position-key="rename-file"/);
  assert.match(remove, /position-key="file-delete"/);
});

test("delete dialog scope updates are wired by the same event name", async () => {
  const remove = await read("../src/components/FileDeleteDialog.vue");
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(remove, /update:rawPairScope/);
  assert.match(viewer, /@update:rawPairScope="rawPairScope = \$event"/);
});

test("viewer registers image-editor save-as context with the main window", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /register-image-editor-context/);
  assert.match(content, /case 'register-image-editor-context'/);
});

test("viewer move/copy uses the shared conflict dialog", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /<FileConflictDialog/);
  assert.match(viewer, /requestFileConflict\(/);
});

test("viewer hides View in new window and exposes the toolbar more button", async () => {
  const menu = await read("../src/common/fileMenu.ts");
  const media = await read("../src/components/MediaViewer.vue");
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(menu, /hideViewInNewWindow/);
  assert.match(media, /viewer-more/);
  assert.match(viewer, /hideViewInNewWindow: true/);
  assert.match(viewer, /@viewer-more="openViewerMoreMenu"/);
});

test("viewer handles Print and Refresh File Info locally", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /printActiveImage/);
  assert.match(viewer, /refreshActiveFileInfo/);
});

test("MoveTo can be dismissed with Escape from the viewer window", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /isInputActive\('MoveTo'\) && event\.key === 'Escape'/);
});

test("More buttons use the localized More... tooltip", async () => {
  const context = await read("../src/components/ContextMenu.vue");
  const media = await read("../src/components/MediaViewer.vue");
  assert.match(context, /tooltip: \{/);
  assert.match(media, /info_panel\.more/);
});

test("all locales define the More tooltip", async () => {
  const fs = await import("node:fs/promises");
  const dir = new URL("../src/locales/", import.meta.url);
  const files = (await fs.readdir(dir)).filter(name => name.endsWith(".json"));
  assert.ok(files.length > 0);
  for (const file of files) {
    const data = JSON.parse(await fs.readFile(new URL(file, dir), "utf8"));
    assert.equal(typeof data.info_panel?.more, "string", `${file} missing info_panel.more`);
  }
});

test("viewer handles album cover and wallpaper actions locally", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /setActiveAlbumCover/);
  assert.match(viewer, /setActiveDesktopWallpaper/);
});

test("MoveTo Enter and Escape are handled in the viewer window", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const moveTo = await read("../src/components/MoveTo.vue");
  assert.match(viewer, /moveToRef\.value\?\.clickOk/);
  assert.match(moveTo, /defineExpose\(\{ clickOk, clickCancel \}\)/);
});

test("viewer refresh syncs the refreshed file back to the main window", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /message: 'file-refreshed'/);
  assert.match(content, /case 'file-refreshed'/);
  assert.match(content, /Object\.assign\(file, refreshedFile\)/);
});

test("both viewer move entries use the shared ownership sync", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /async function applyMovedFile/);
  const calls = [...viewer.matchAll(/await applyMovedFile\(file, movedPath/g)];
  assert.equal(calls.length, 2, "library and system-folder moves must share sync");
  assert.match(viewer, /message: 'file-moved'/);
  assert.match(viewer, /file: updatedFile/);
  assert.match(viewer, /file\?\.album_id \|\| libConfig\.album\.id/);
  assert.match(content, /const sourceAlbumId = Number\(file\?\.album_id/);
});

test("moving outside the library drops the deleted viewer identity", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /move_file_outside_library removes the database row/);
  assert.match(viewer, /if \(!libraryDestination\)/);
  assert.match(viewer, /fileIds: \[file\.id\]/);
  assert.match(viewer, /albumId: Number\(file\.album_id/);
  assert.match(viewer, /:file="null"/);
  assert.match(viewer, /:fileCount="0"/);
  assert.doesNotMatch(viewer, /class="absolute top-0 left-0 right-0 z-80"/);
  assert.match(viewer, /keep the full MediaViewer\/image container mounted/);
});

test("trash-failure retry is built from failed components only", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /buildDeleteRetryTargets\(plan\.files, failedIds\)/);
});

test("normal deletion navigation waits for Content's settled file count", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /source === 'image-viewer' && !isCompareModeSession\.value/);
  assert.match(content, /fileCount: viewerFileCount/);
  assert.match(content, /source: 'content'/);
});

test("deleting one pair member refreshes the surviving member", async () => {
  const content = await read("../src/components/Content.vue");
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(content, /survivorIds/);
  assert.match(content, /updatedFiles/);
  assert.match(content, /live_photo_video_id/);
  assert.match(viewer, /applyFileMetaToPanes\(Number\(updatedFile\.id\), updatedFile\)/);
});

test("delete failedCount is reported instead of silently closing", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /const failedCount = Math\.max\(0, Number\(result\.failedCount/);
  assert.match(viewer, /msgbox\.raw_pair_delete\.failed/);
});

test("deleting a RAW also re-queries to surface the surviving companion", async () => {
  const content = await read("../src/components/Content.vue");
  assert.match(content, /surviveCompanionByDeletedPrimary/);
  assert.match(content, /surviveCompanionByDeletedPrimary\.size > 0/);
  assert.match(content, /await updateContent\(true\)/);
  assert.match(content, /imageViewerSession\.value = \{ \.\.\.session, files: nextFiles \}/);
});

test("pair repair collects known files from both list and compare snapshot", async () => {
  const content = await read("../src/components/Content.vue");
  assert.match(content, /const knownFiles = new Map<number, any>\(\)/);
  assert.match(content, /imageViewerSession\.value\.mode === 'compare'/);
  assert.match(content, /knownFiles\.set\(Number\(file\.id\), file\)/);
  assert.match(content, /for \(const file of knownFiles\.values\(\)\)/);
});

test("rename refreshes companion paths in the viewer and main list", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /rename_file also renames the paired companion/);
  assert.match(viewer, /file: updatedFile/);
  assert.match(content, /if \(renamedFile\) Object\.assign\(file, renamedFile\)/);
  assert.match(content, /Object\.assign\(sessionFile, renamedFile\)/);
});

test("surviving panes shift their indices after an earlier deletion", async () => {
  const content = await read("../src/components/Content.vue");
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(content, /deletedIndices/);
  assert.match(viewer, /const shiftForIndex =/);
  assert.match(viewer, /fileIndex\.value - shiftForIndex\(fileIndex\.value\)/);
  assert.match(viewer, /rightFileIndex\.value - shiftForIndex\(rightFileIndex\.value\)/);
});

test("viewer delete dialog loads thumbnails as backend data URLs", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /getFileThumbById/);
  assert.match(viewer, /getThumbnailDataUrl/);
  assert.match(viewer, /function loadDeleteThumbnails/);
  assert.match(viewer, /deletePlan = shallowRef<FileDeletePlan \| null>/);
  assert.match(viewer, /deletePlan\.value !== plan/);
  assert.doesNotMatch(viewer, /getThumbUrl\(target\.id/);
});

test("image editor overwrite reloads the viewer even when the source left the list", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const content = await read("../src/components/Content.vue");
  assert.match(viewer, /case 'file-saved'/);
  assert.match(viewer, /uiStore\.updateFileVersion\(savedFile\.file_path\)/);
  assert.match(content, /message: 'file-saved'/);
  assert.match(content, /getFileInfo\(sourceId\)/);
});

test("viewer deletion reports its snapshot count when the main list moved away", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /fileCount: isCompareModeSession\.value/);
  assert.match(viewer, /fileCount\.value - deletedIds\.length/);
});


test("Compare histogram sources are lazy and track only current visible photos", async () => {
  const source = await read("../src/views/ImageViewer.vue");
  const start = source.indexOf("const compareHistogramSources =");
  const body = source.slice(start, source.indexOf("const showTaggingDialog", start));
  const enabled = ref(false);
  const compare = ref(true);
  const split = ref(2);
  const panes = ref(["left", "right"]);
  const files = ref({
    left: { id: 1, file_type: 1 }, right: { id: 2, file_type: 3 },
    bottomLeft: { id: 3, file_type: 1 }, bottomRight: { id: 4, file_type: 2 },
  });
  const ids = ref({ left: 1, right: 2, bottomLeft: 3, bottomRight: 4 });
  const requests = [];
  const sources = new Function("computed", "showCompareHistograms", "isCompareModeSession", "splitCount", "visiblePanes", "getFileInfoByPane", "getFileIdByPane", "getThumbUrl", "config",
    ts.transpile(body, { target: ts.ScriptTarget.ES2022 }) + "; return compareHistogramSources;",
  )(computed, enabled, compare, split, panes, pane => files.value[pane], pane => ids.value[pane], id => { requests.push(id); return `cached:${id}`; }, { settings: { thumbnailSize: 512 } });
  assert.deepEqual(sources.value, {});
  assert.deepEqual(requests, []);
  enabled.value = true;
  assert.deepEqual(sources.value, { left: "cached:1", right: "cached:2" });
  split.value = 4;
  panes.value = ["left", "right", "bottomLeft", "bottomRight"];
  assert.deepEqual(sources.value, { left: "cached:1", right: "cached:2", bottomLeft: "cached:3" });
  ids.value.left = 5;
  assert.equal(sources.value.left, undefined, "hide the previous file while the next file loads");
  files.value.left = { id: 5, file_type: 1 };
  assert.equal(sources.value.left, "cached:5");
  enabled.value = false;
  const before = requests.length;
  assert.deepEqual(sources.value, {});
  assert.equal(requests.length, before);
  enabled.value = true;
  compare.value = false;
  assert.deepEqual(sources.value, {});
  compare.value = true;
  split.value = 1;
  assert.deepEqual(sources.value, {});
});

test("Compare histogram toggle follows Link and uses a shared persisted state", async () => {
  const media = await read("../src/components/MediaViewer.vue");
  const viewer = await read("../src/views/ImageViewer.vue");
  const controls = media.slice(media.indexOf('v-if="mode === 2 && showSyncViewportControl"'), media.indexOf('<ContextMenu v-if="mode !== 2"'));
  assert.ok(controls.indexOf("toggle-histograms") > controls.indexOf("toggle-sync-viewport"));
  assert.match(controls, /:selected="showHistograms"/);
  assert.match(viewer, /const showCompareHistograms = computed\(/);
  assert.match(viewer, /:showHistograms="showCompareHistograms"/);
  assert.match(viewer, /v-if="compareHistogramSources\[pane\]"/);
});


test("Compare histogram preference persists through config and defaults to off for old settings", async () => {
  const source = await read("../src/views/ImageViewer.vue");
  const start = source.indexOf("const showCompareHistograms = computed(");
  const body = source.slice(start, source.indexOf("const compareFileCount", start));
  const create = config => new Function("computed", "config",
    ts.transpile(body, { target: ts.ScriptTarget.ES2022 }) + "; return showCompareHistograms;",
  )(computed, reactive(config));
  const config = { imageViewer: { isSyncViewport: true, isFullScreen: false } };
  const preference = create(config);
  assert.equal(preference.value, false);
  preference.value = true;
  assert.equal(config.imageViewer.showHistograms, true);
  assert.equal(config.imageViewer.isSyncViewport, true);
  const reopened = create(JSON.parse(JSON.stringify(config)));
  assert.equal(reopened.value, true);
  reopened.value = false;
  assert.equal(reopened.value, false);
  const legacy = {};
  const legacyPreference = create(legacy);
  assert.equal(legacyPreference.value, false);
  legacyPreference.value = true;
  assert.equal(legacy.imageViewer.showHistograms, true);
  const defaults = await read("../src/stores/configStore.js");
  assert.match(defaults, /showHistograms: false/);
});


test("Compare fits stay per-pane and a new compare session fits every pane", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  const start = viewer.indexOf("function handleViewportChange");
  const body = viewer.slice(start, viewer.indexOf("function getZoomFitByPane", start));
  const applied = [];
  const display = {};
  const run = new Function(
    "paneDisplayFit", "splitCount", "isSyncViewport", "syncingPane", "visiblePanes", "getViewerRef",
    ts.transpile(body, { target: ts.ScriptTarget.ES2022 }) + "; return handleViewportChange;",
  )(
    display, { value: 2 }, { value: true }, { value: "" }, { value: ["left", "right"] },
    pane => ({ applyViewportState: (viewport, silent) => applied.push([pane, viewport, silent]) }),
  );

  // A pane fitting itself must not move the linked pane.
  run({ scale: 0.25, isZoomFit: true }, "left");
  assert.deepEqual(applied, []);
  assert.equal(display.left, true);

  // User zoom/pan still syncs, silently.
  run({ scale: 0.5, isZoomFit: false }, "left");
  assert.deepEqual(applied, [["right", { scale: 0.5, isZoomFit: false }, true]]);

  assert.match(viewer, /resetSplit[\s\S]{0,600}fitAllVisiblePanes\(\)/);
  assert.match(viewer, /@zoom-fit="zoomToFitCommand"/);

  const image = await read("../src/components/Image.vue");
  const toggle = image.slice(image.indexOf("const toggleZoomFit"), image.indexOf("const updateZoomFit"));
  assert.match(toggle, /emit\('update:isZoomFit', nextFit\)/);
});


test("Compare histograms disable the hover line and floating legend", async () => {
  const viewer = await read("../src/views/ImageViewer.vue");
  assert.match(viewer, /:show-hover="false"/);

  const source = await read("../src/components/ImageHistogram.vue");
  const body = source.slice(source.indexOf("function onHistogramMove"), source.indexOf("function formatLegendValue"));
  const props = { showHover: false };
  const hoverX = ref(0);
  const hoverBin = ref(null);
  const run = new Function(
    "props", "hoverX", "hoverBin", "HISTOGRAM_BIN_COUNT",
    ts.transpile(body, { target: ts.ScriptTarget.ES2022 }) + "; return { onHistogramMove };",
  )(props, hoverX, hoverBin, 256);
  const event = { clientX: 50, currentTarget: { getBoundingClientRect: () => ({ left: 0, width: 100 }) } };

  run.onHistogramMove(event);
  assert.equal(hoverBin.value, null);
  props.showHover = true;
  run.onHistogramMove(event);
  assert.equal(hoverBin.value, 128);
});
