'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const read = f => fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', f), 'utf8');
const app = read('app.js');
const admin = read('admin.js');
const optd = read('option-d.css');

function between(start, end) {
  const a = app.indexOf(start), b = app.indexOf(end, a);
  assert.ok(a >= 0 && b > a, start);
  return app.slice(a, b);
}
const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

test('linked-account icons have no tick badge; the popover still says Verified or Linked', () => {
  const ctx = { esc, BRAND: { steam: ['Steam', '#fff', 'M0'], spotify: ['Spotify', '#0f0', 'M1'] } };
  vm.createContext(ctx);
  vm.runInContext(between('const CONN_TINT', 'function placeConnPop'), ctx);
  const html = ctx.connIconsHtml([{ provider: 'steam', verified: true, display: 'Sam' }, { provider: 'spotify', verified: true }]);
  assert.doesNotMatch(html, /conn-vt|<i[ >]/);
  assert.match(html, /aria-label="Steam account, Sam, verified"/);
  assert.match(html, /aria-label="Spotify account, linked"/);
  assert.match(html, /<span class="conn-ok">✓ Verified<\/span>/);
  assert.match(html, /<span class="conn-linked">Linked<\/span>/);
  assert.doesNotMatch(optd, /\.conn-vt/);
});

test('the Playing verb is wrapped and the game name stays escaped', () => {
  const ctx = {
    esc, encodeURIComponent, isUnlisted: g => !g || g === 'unlisted', icon: () => '', gameHref: id => '/games/' + id,
    listenText: () => '', listenStatusHtml: () => '', playMins: () => '47 min',
  };
  vm.createContext(ctx);
  vm.runInContext(between('function presenceLine', 'function genreParts'), ctx);
  for (const game_id of ['g', 'manual:mine']) {
    const { html } = ctx.presenceLine({ status: 'online', game_id, game_name: '<img src=x> & "y"', session_started_at: 'x' }, true);
    assert.ok(html.startsWith('<span class="st-verb">Playing </span>'));
    assert.match(html, /<span class="st-txt">&lt;img src=x&gt; &amp; &quot;y&quot;<\/span>/);
    assert.match(html, /<span class="tm"> · 47 min<\/span>$/);
    assert.doesNotMatch(html, /<img/);
  }
  for (const status of ['online', 'away', 'offline']) {
    assert.doesNotMatch(ctx.presenceLine({ status }, true).html, /st-verb/);
  }
});

test('presence weights are scoped to the profile header, and 600 only to a playing name', () => {
  assert.match(optd, /\.pinfo \.hero-status \.st-verb,\.pinfo \.hero-status \.tm\{[^}]*font-weight:400;color:#B3B5B8\}/);
  assert.match(optd, /\.pinfo \.hero-status \.st-verb~\.st-txt,\.pinfo \.hero-status \.st-verb~\.pres-game \.st-txt\{font-weight:600;/);
  assert.doesNotMatch(optd, /\.pinfo \.hero-status \.st-txt\{/);
  for (const rule of optd.match(/[^{}]*\.st-verb[^{}]*\{/g)) {
    for (const sel of rule.replace(/\/\*[\s\S]*?\*\//g, '').replace(/:not\([^)]*\)/g, '').split(',')) {
      assert.match(sel.trim(), /^\.pinfo \.hero-status |^$/, sel);
    }
  }
});

test('short September is "Sep"; long month, weekday, year and time zone are unchanged', () => {
  const ctx = { Intl, ZONE: 'Australia/Sydney' };
  vm.createContext(ctx);
  vm.runInContext(between('const sepMonth', 'const dayFmt'), ctx);
  const run = code => vm.runInContext(code, ctx);
  assert.equal(run('sepMonth("29 Sept 2026")'), '29 Sep 2026');
  assert.equal(run('sepMonth("Tuesday 29 September 2026")'), 'Tuesday 29 September 2026');
  // 29 Sep 23:00 UTC is already 30 Sep in Sydney.
  const at = 'new Date("2026-09-29T23:00:00Z")';
  const fmt = zone => run(`shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: "${zone}" }).format(${at})`);
  assert.equal(fmt('UTC'), '29 Sep 2026');
  assert.equal(fmt('Australia/Sydney'), '30 Sep 2026');
});

test('every short-month formatter goes through the helper', () => {
  for (const src of [app, admin, read('hero.js'), read('skel.js')]) {
    const direct = (src.match(/new Intl\.DateTimeFormat\([^)]*month: "short"[^)]*\)/g) || []);
    assert.deepEqual(direct, []);
    assert.doesNotMatch(src, /toLocaleDateString\([^)]*"short"/);
  }
  assert.match(app, /sepMonth\(new Date\(t\)\.toLocaleString\(undefined, \{ dateStyle: "medium"/);
  assert.match(admin, /const dt = shortMonthFmt\(\{/);
  assert.match(app, /window\.FL = \{[^}]*\bshortMonthFmt\b/);
});

test('the profile header game name underlines on keyboard focus as well as hover', () => {
  assert.match(optd, /a\.pres-game:hover \.st-txt\{text-decoration:underline\}/);
  assert.match(optd, /\.pinfo \.hero-status a\.pres-game:focus-visible \.st-txt\{text-decoration:underline\}/);
});

test('mobile: 16px between header rows, 12px between avatar and name', () => {
  assert.match(optd, /@media \(max-width:768px\)\{[\s\S]*?\.pid\{display:grid;grid-template-columns:72px minmax\(0,1fr\);gap:12px;row-gap:16px;/);
});

test('a long game name wraps and the duration stays in one piece', () => {
  assert.match(optd, /\.st-verb~\.pres-game \.st-txt\{[^}]*min-width:0;overflow-wrap:anywhere\}/);
  assert.match(optd, /\.pinfo \.hero-status \.tm\{white-space:nowrap\}/);
  assert.match(optd, /\.pinfo \.hero-status \.st-verb,\.pinfo \.hero-status \.tm\{flex:none;/);
});
