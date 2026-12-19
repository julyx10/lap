import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  readFileSync,
  writeFileSync,
  readdirSync,
  unlinkSync,
  existsSync,
} from "node:fs";
import { createHash } from "node:crypto";
import {
  createState,
  addDuplicateFixtures,
} from "../demo-native/fixtures.mjs";
const require = createRequire(
  new URL("../../src-vite/package.json", import.meta.url),
);
const load = async (name) => import(pathToFileURL(require.resolve(name)).href);
const { build } = await load("vite");
const { default: vue } = await load("@vitejs/plugin-vue");
const { default: tailwind } = await load("@tailwindcss/vite");
const { default: svg } = await load("vite-svg-loader");
const appPackage = JSON.parse(
  readFileSync(new URL("../../src-vite/package.json", import.meta.url), "utf8"),
);
const root = fileURLToPath(new URL("../demo-native/", import.meta.url));
const app = fileURLToPath(new URL("../../src-vite/src/", import.meta.url));
const out = fileURLToPath(new URL("../public/demos/lap/", import.meta.url));
const seed = addDuplicateFixtures(createState());
seed.photos[0].comment = "A sample memory from the Lap demo library.";
seed.photos.forEach(
  (p) => (p.base64 = readFileSync(`${out}/${p.image}`).toString("base64")),
);
writeFileSync(`${root}/fixtures.generated.json`, JSON.stringify(seed));
const sourceFiles = [
  "views/Home.vue",
  "views/Settings.vue",
  "views/ImageViewer.vue",
  "views/ImageEditor.vue",
  "views/Montage.vue",
  "components/TaggingDialog.vue",
  "components/FavoriteRatingControl.vue",
  "components/Library.vue",
  "components/Content.vue",
  "components/CollectionTray.vue",
  "components/RefreshFileInfoDialog.vue",
  "components/SearchableSelect.vue",
  "composables/useLibraryChangeRefresh.ts",
  "common/availability.ts",
  "common/fileMenu.ts",
  "common/utils.ts",
  "components/AlbumList.vue",
  "components/AlbumFolder.vue",
  "components/SmartAlbumList.vue",
  "components/SmartAlbumEdit.vue",
  "components/ToolbarSearch.vue",
  "components/FilterPanel.vue",
  "components/Tag.vue",
  "components/Calendar.vue",
  "components/Person.vue",
  "components/Location.vue",
  "components/Camera.vue",
  "components/SelectionPanel.vue",
  "components/DedupPane.vue",
  "components/FileInfo.vue",
  "components/ManageLibraries.vue",
  "components/ModalDialog.vue",
  "components/FileInfoFieldsDialog.vue",
  "components/ExternalAppsDialog.vue",
  "components/AlbumEdit.vue",
  "components/BatchRenameDialog.vue",
  "components/EditCaptureMetadataDialog.vue",
  "components/EditMetadataDialog.vue",
  "components/TButton.vue",
  "components/InfoTooltip.vue",
  "stores/configStore.js",
  "components/ImageHistogram.vue",
  "components/MediaViewer.vue",
  "assets/app.css",
];
writeFileSync(
  `${out}/source-manifest.json`,
  JSON.stringify(
    {
      components: sourceFiles.map((path) => ({
        path: `src-vite/src/${path}`,
        sha256: createHash("sha256")
          .update(readFileSync(`${app}/${path}`))
          .digest("hex"),
      })),
    },
    null,
    2,
  ) + "\n",
);
await build({
  configFile: false,
  root,
  base: "./",
  define: {
    __LAP_APP_VERSION__: JSON.stringify(appPackage.version),
  },
  plugins: [
    {
      name: "clean-superseded-demo-bundles",
      writeBundle(_options, bundle) {
        const dir = `${out}/assets`;
        if (existsSync(dir))
          for (const name of readdirSync(dir))
            if (!bundle[`assets/${name}`]) unlinkSync(`${dir}/${name}`);
      },
    },
    {
      name: "lap-browser-adapter",
      enforce: "pre",
      transform(code, id) {
        if (id.endsWith("/components/TButton.vue"))
          return code.replace(
            'role="button"',
            'role="button" :data-demo-tooltip="tooltip"',
          );
        const component = id.match(
          /\/(Library|AlbumList|SmartAlbumList|ToolbarSearch|Tag|Calendar|Person|Location|Camera|SelectionPanel|DedupPane|FileInfo)\.vue$/,
        )?.[1];
        if (component === "DedupPane")
          return code.replace(
            '<div class="w-full h-full rounded-box',
            '<div data-demo-component="DedupPane" class="w-full h-full rounded-box',
          );
        if (component)
          return code.replace(
            /(<template>\s*<div)/,
            '$1 data-demo-component="' + component + '"',
          );
        if (id.endsWith("/common/utils.ts"))
          return code.replaceAll(
            'const base = `${scheme}/${_thumbLibraryId}/${fileId}`;',
            'const base = demoMediaUrl(fileId);',
          ).replace(
            /export function getAssetSrc\([^]*?\n\}/,
            'export function getAssetSrc(filePath: string, fileVersion = 0): string { return filePath ? convertFileSrc(filePath) : ""; }',
          ).replace(/^/, 'import { demoMediaUrl, convertFileSrc } from "' + root + '/tauri.mjs";\n');
        const windowView = id.match(/\/views\/(Settings|ImageViewer|ImageEditor|Montage)\.vue$/)?.[1];
        if (windowView) {
          const label = windowView.toLowerCase();
          code = code.replace("const appWindow = getCurrentWebviewWindow()", `const appWindow = getCurrentWebviewWindow('${label}')`);
          if (code.includes("window.location.search") || code.includes("router.currentRoute.value.query")) {
            code = code.replaceAll("window.location.search", "demoWindowSearch.value")
              .replaceAll("router.currentRoute.value.query", "Object.fromEntries(new URLSearchParams(demoWindowSearch.value))")
              .replace('<script setup lang="ts">', `<script setup lang="ts">\nimport { demoWindowSearch } from "${root}/tauri.mjs";`);
          }
          return code;
        }
      },
    },
    vue(),
    tailwind(),
    svg(),
  ],
  resolve: {
    alias: [
      { find: /^@tauri-apps\/.*/, replacement: `${root}/tauri.mjs` },
      { find: "@", replacement: app },
      ...[
        "vue",
        "pinia",
        "vue-i18n",
        "vue-router",
        "pinia-plugin-persistedstate",
      ].map((name) => ({
        find: new RegExp("^" + name + "$"),
        replacement: require.resolve(name),
      })),
    ],
    dedupe: ["vue", "pinia", "vue-i18n"],
  },
  build: {
    outDir: out,
    emptyOutDir: false,
    sourcemap: false,
    chunkSizeWarningLimit: 1500,
  },
});
