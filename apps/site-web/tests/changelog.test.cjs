const { readFileSync } = require('node:fs');
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');

const app = readFileSync(__dirname + '/../static/assets/app.js', 'utf8');
const page = readFileSync(__dirname + '/../pages/changelog.html', 'utf8');

function clDate() {
  const start = app.indexOf('const clDate =');
  const end = app.indexOf('\nfunction clSection', start);
  return vm.runInNewContext(app.slice(start, end) + '; clDate');
}

test('published API entries replace the shipped fallback instead of merging with it', () => {
  assert.ok(app.includes('$$(".changelog section[data-k]").forEach(el => el.remove())'));
  assert.ok(app.includes('d.entries.forEach(e => pager.before(clSection(e)))'));
  assert.equal(app.includes('[...fresh, ...old]'), false);
  assert.equal(app.includes('slot in by date'), false);
});

test('changelog dates parse with or without a Website/App prefix glued on', () => {
  const parse = clDate();
  assert.ok(parse('30 November 2026') > 0);
  assert.equal(parse('Website30 November 2026'), parse('30 November 2026'));
  assert.equal(parse('App 2 November 2026'), parse('2 November 2026'));
  assert.ok(parse('4 November 2026') < parse('10 November 2026'));
  assert.ok(parse('10 November 2026') < parse('24 November 2026'));
});

test('shipped changelog.html has mid-November history and does not jump 4 Nov to 24 Nov', () => {
  for (const needle of [
    '0.3.0-beta.11',
    '0.3.0-beta.11.1',
    '0.3.0-beta.11.2',
    '0.3.0-beta.11.3',
    '0.3.0-beta.11.4',
    '8 December 2026',
    '10 November 2026',
    '11 November 2026',
    '12 November 2026',
    '15 November 2026',
    '16 November 2026',
    '17 November 2026',
    '22 November 2026',
    '23 November 2026',
    '24 November 2026',
    '4 November 2026',
    '29 November 2026',
    '30 November 2026',
    'WoW character cards on profiles',
    'Admin: Fetch all missing button for game art',
  ]) assert.ok(page.includes(needle), needle);
  // data-date on every section so a no-JS fallback can still be sorted
  const secs = page.split('<section ').length - 1;
  const dated = page.split('data-date="').length - 1;
  assert.equal(secs, dated);
  assert.ok(secs >= 30);
});
