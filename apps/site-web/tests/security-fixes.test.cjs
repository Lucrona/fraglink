const { readFileSync } = require('node:fs');
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');

const app = readFileSync(__dirname + '/../static/assets/app.js', 'utf8');

function safeNext() {
  const start = app.indexOf('function safeNext');
  const end = app.indexOf('\n', start);
  return vm.runInNewContext(app.slice(start, end) + '; safeNext');
}

test('?next= only ever stays on this site', () => {
  const next = safeNext();
  assert.equal(next('/settings#security'), '/settings#security');
  assert.equal(next('/u/someone?tab=games'), '/u/someone?tab=games');
  for (const bad of ['https://evil.example', '//evil.example', '/\\evil.example',
    '/\t/evil.example', '/\n/evil.example', '/\r/evil.example', '']) {
    assert.ok(!next(bad), JSON.stringify(bad));
  }
});

test('the copyable embed code escapes the display name', () => {
  assert.ok(app.includes('alt="${esc(p.display_name || p.handle)} on Fraglink"'));
  assert.equal(app.includes('alt="${p.display_name || p.handle} on Fraglink"'), false);
});
