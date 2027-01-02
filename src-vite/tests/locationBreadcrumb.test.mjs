import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import ts from 'typescript';

// The location breadcrumb navigates a country > region > place title. Extract
// the sidebar branch from Content.vue and run it against the three shapes the
// selection can take.
const source = fs.readFileSync(new URL('../src/components/Content.vue', import.meta.url), 'utf8');
const start = source.indexOf('// Location: segments navigate');
const end = source.indexOf('// Camera: clicking parent segment', start);
assert.ok(start >= 0 && end > start, 'location breadcrumb branch not found in Content.vue');
const code = source.slice(start, end);

const SIDEBAR = { LOCATION: 4 };

function navigate(segmentIndex, selection) {
  const libConfig = { location: { ...selection } };
  new Function('SIDEBAR', 'libConfig', 'sidebarIndex', 'segmentIndex', code)(
    SIDEBAR, libConfig, SIDEBAR.LOCATION, segmentIndex,
  );
  return libConfig.location;
}

test('the country segment drops both the region and the place', () => {
  assert.deepEqual(
    navigate(0, { cc: 'US', admin1: 'California', name: 'San Francisco' }),
    { cc: 'US', admin1: null, name: null },
  );
});

test('the region segment drops only the place', () => {
  assert.deepEqual(
    navigate(1, { cc: 'US', admin1: 'California', name: 'San Francisco' }),
    { cc: 'US', admin1: 'California', name: null },
  );
});

test('a selection without a country code keeps navigating to the region', () => {
  assert.deepEqual(
    navigate(0, { cc: null, admin1: 'California', name: 'San Francisco' }),
    { cc: null, admin1: 'California', name: null },
  );
});

test('Hong Kong country breadcrumb clears the skipped region and place', () => {
  assert.deepEqual(
    navigate(0, { cc: 'HK', admin1: '', name: 'Hong Kong' }),
    { cc: 'HK', admin1: null, name: null },
  );
});

const locationTreeSource = fs.readFileSync(new URL('../src/common/locationTree.js', import.meta.url), 'utf8')
  .replace(/^import\s+.*from\s+['"][^'"]+['"];?\n?/gm, '')
  .replaceAll('export ', '');
const { buildCountryChildren } = new Function(
  'getLocalizedAdmin1',
  'getLocalizedCity',
  ts.transpile(locationTreeSource, { target: ts.ScriptTarget.ES2022 }) + '; return { buildCountryChildren };',
)((_cc, val) => val, (_cc, val) => val);

test('regions and direct places sort together by name and count', () => {
  const regions = [
    { admin1: '', names: ['Z', 'B', ''], counts: [2, 9, 3] },
    { admin1: 'A', names: ['City'], counts: [5] },
  ];
  assert.deepEqual(buildCountryChildren(regions, 0, 'en').map(n => n.name), ['A', 'B', 'Z']);
  assert.deepEqual(buildCountryChildren(regions, 1, 'en').map(n => n.name), ['Z', 'B', 'A']);
  assert.deepEqual(buildCountryChildren(regions, 2, 'en').map(n => n.name), ['Z', 'A', 'B']);
  assert.deepEqual(buildCountryChildren(regions, 3, 'en').map(n => n.name), ['B', 'A', 'Z']);
});

test('country-only records have no expandable children', () => {
  assert.deepEqual(buildCountryChildren([{ admin1: '', names: [''], counts: [4] }], 0, 'en'), []);
});

const locationSource = fs.readFileSync(new URL('../src/components/Location.vue', import.meta.url), 'utf8');
const restoreCode = locationSource.slice(locationSource.indexOf('function restoreLocationSelection()'),
  locationSource.indexOf('/// click location icon'))
  .replaceAll(': any', '').replaceAll(' as any', '');

function restoreSelection(selection, regions) {
  const libConfig = { location: { ...selection } };
  new Function('libConfig', 'locations', 'expandedCountries', restoreCode + ';restoreLocationSelection();')(
    libConfig, { value: regions }, { value: new Set() },
  );
  return libConfig.location;
}

test('a missing direct place falls back to the country without an empty-region filter', () => {
  assert.deepEqual(restoreSelection({ cc: 'HK', admin1: '', name: 'Hong Kong' },
    [{ cc: 'HK', admin1: '', names: [''], counts: [1] }]),
  { cc: 'HK', admin1: null, name: null });
});

test('a missing place with a known region falls back to that region', () => {
  assert.deepEqual(restoreSelection({ cc: 'US', admin1: 'California', name: 'San Francisco' },
    [{ cc: 'US', admin1: 'California', names: ['Los Angeles'], counts: [1] }]),
  { cc: 'US', admin1: 'California', name: null });
});

test('an existing direct place keeps its exact selection', () => {
  assert.deepEqual(restoreSelection({ cc: 'HK', admin1: '', name: 'Hong Kong' },
    [{ cc: 'HK', admin1: '', names: ['Hong Kong'], counts: [1] }]),
  { cc: 'HK', admin1: '', name: 'Hong Kong' });
});

test('getCountryName and buildLocationBreadcrumbs localize countries and build navigable hierarchy', () => {
  const utilsSource = fs.readFileSync(new URL('../src/common/utils.ts', import.meta.url), 'utf8');
  const geoSlice = utilsSource.slice(
    utilsSource.indexOf('export function formatGeoLocation('),
    utilsSource.indexOf('/// Format EXIF numeric values'),
  );
  const countrySlice = utilsSource.slice(
    utilsSource.indexOf('// get country name from country code'),
    utilsSource.indexOf('// Each list owns its cursor lock'),
  );
  const compiled = ts.transpileModule(`${geoSlice}\n${countrySlice}`, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const mod = { exports: {} };
  new Function('exports', 'module', compiled)(mod.exports, mod);
  const { buildLocationBreadcrumbs, formatLocationBreadcrumb, getCountryName } = mod.exports;

  assert.equal(getCountryName('cn', 'zh-CN'), new Intl.DisplayNames(['zh-CN'], { type: 'region' }).of('CN'));
  assert.equal(getCountryName('US', 'en'), new Intl.DisplayNames(['en'], { type: 'region' }).of('US'));

  const items = buildLocationBreadcrumbs({ geo_cc: 'cn', geo_admin1: 'Guangdong', geo_name: 'Shenzhen' }, 'zh-CN');
  assert.deepEqual(items.map(item => item.label), [
    new Intl.DisplayNames(['zh-CN'], { type: 'region' }).of('CN'),
    'Guangdong',
    'Shenzhen',
  ]);
  assert.deepEqual(items.map(item => item.target), [
    { cc: 'CN', admin1: '', name: '', depth: 1 },
    { cc: 'CN', admin1: 'Guangdong', name: '', depth: 2 },
    { cc: 'CN', admin1: 'Guangdong', name: 'Shenzhen', depth: 3 },
  ]);

  const direct = buildLocationBreadcrumbs({ geo_cc: 'HK', geo_admin1: '', geo_name: 'Central' }, 'en');
  assert.deepEqual(direct.map(item => item.target), [
    { cc: 'HK', admin1: '', name: '', depth: 1 },
    { cc: 'HK', admin1: '', name: 'Central', depth: 3 },
  ]);

  assert.equal(
    formatLocationBreadcrumb({ geo_cc: 'JP', geo_admin1: 'Tokyo', geo_name: 'Shibuya' }, 'zh-CN'),
    `${new Intl.DisplayNames(['zh-CN'], { type: 'region' }).of('JP')} > Tokyo > Shibuya`,
  );
});

test('FileInfo uses Breadcrumb for Location and Content handles location temp view breadcrumbs', () => {
  const fileInfoSource = fs.readFileSync(new URL('../src/components/FileInfo.vue', import.meta.url), 'utf8');
  const editDialogSource = fs.readFileSync(new URL('../src/components/EditCaptureMetadataDialog.vue', import.meta.url), 'utf8');
  const breadcrumbSource = fs.readFileSync(new URL('../src/components/Breadcrumb.vue', import.meta.url), 'utf8');
  const templateEnd = fileInfoSource.indexOf('</template>');
  const templateSource = fileInfoSource.slice(0, templateEnd);
  assert.ok(!templateSource.includes('locale.value'), 'FileInfo template must not use locale.value because top-level refs unwrap');
  assert.match(fileInfoSource, /<Breadcrumb[\s\S]*?:icon="IconLocation"[\s\S]*?:items="locationBreadcrumbs"[\s\S]*?@navigate="navigateLocation"/);
  assert.match(editDialogSource, /<Breadcrumb[\s\S]*?:icon="IconLocation"[\s\S]*?:items="locationBreadcrumbs"[\s\S]*?disabled/);
  assert.match(breadcrumbSource, /v-if="icon && items\.length > 0"/);
  assert.ok(source.includes("if (tempViewMode.value === 'location')"), 'Content should drill parent segments inside location temp view');
  assert.ok(source.includes('locationDepth: depth'), 'Content location temp view should pass locationDepth');
});
