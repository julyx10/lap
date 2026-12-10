import test from 'node:test';
import assert from 'node:assert/strict';
import { STARTUP_HEAL_INTERVAL_MS, shouldHealAtStartup } from '../src/common/thumbHeal.js';

const now = Date.parse('2026-12-10T12:00:00Z');

test('the startup heal runs at most once per interval', () => {
  assert.equal(shouldHealAtStartup({ now, last: 0 }), true, 'a library that never healed gets its first pass');
  assert.equal(shouldHealAtStartup({ now, last: undefined }), true);
  assert.equal(shouldHealAtStartup({ now, last: now - STARTUP_HEAL_INTERVAL_MS - 1 }), true);
  assert.equal(shouldHealAtStartup({ now, last: now - STARTUP_HEAL_INTERVAL_MS }), false, 'the boundary is exclusive');
  assert.equal(shouldHealAtStartup({ now, last: now - 1000 }), false, 'a recent pass is skipped');
});

test('a clock moving backwards re-arms the heal', () => {
  // Without this the stored timestamp can sit in the future and disable the heal for good.
  assert.equal(shouldHealAtStartup({ now, last: now + STARTUP_HEAL_INTERVAL_MS }), true);
  assert.equal(shouldHealAtStartup({ now, last: now + 1 }), true);
});
