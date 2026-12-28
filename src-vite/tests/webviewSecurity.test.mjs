import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const read = path => fs.readFileSync(new URL(path, import.meta.url), 'utf8');

test('map labels are shown as plain text, never parsed as markup', async () => {
  const { textLabel } = await import('../src/common/textLabel.js');
  const created = [];
  const doc = {
    createElement(tag) {
      const node = { tag, textContent: '', set innerHTML(_) { assert.fail('label must not be parsed'); } };
      created.push(node);
      return node;
    },
  };
  const label = textLabel('<b>Morning walk</b>', doc);
  assert.equal(label, created[0]);
  assert.equal(label.textContent, '<b>Morning walk</b>');
});

test('the GPX tooltip uses the plain-text label', () => {
  assert.match(read('../src/components/PhotoMapView.vue'), /\.bindTooltip\(textLabel\(label\)/);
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
