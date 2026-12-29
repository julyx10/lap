import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const read = path => fs.readFileSync(new URL(path, import.meta.url), 'utf8');

test('the GPX tooltip uses a plain-text DOM node, never parsed as markup', () => {
  const source = read('../src/components/PhotoMapView.vue');
  assert.match(source, /function textLabel\([\s\S]*?createElement\('span'\)[\s\S]*?\.textContent\s*=\s*String\(/);
  assert.match(source, /\.bindTooltip\(textLabel\(label\)/);
});

test('the app ships a restrictive content security policy', () => {
  const { app } = JSON.parse(read('../../src-tauri/tauri.conf.json'));
  const csp = app.security.csp;
  assert.ok(csp, 'a CSP is configured');
  assert.equal(csp['default-src'], "'self'");
  assert.equal(csp['script-src'], "'self'");
  assert.equal(csp['object-src'], "'none'");
  assert.equal(csp['base-uri'], "'none'");
  assert.equal(csp['frame-src'], "'none'");
  assert.notEqual(app.withGlobalTauri, true);
});
