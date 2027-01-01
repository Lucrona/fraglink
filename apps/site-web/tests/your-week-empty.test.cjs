'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const assets = path.join(__dirname, '..', 'static', 'assets');
const app = fs.readFileSync(path.join(assets, 'app.js'), 'utf8');
const css = fs.readFileSync(path.join(assets, 'option-d.css'), 'utf8');
const source = app.slice(app.indexOf('function recentGamesOf'), app.indexOf('pages.home = async'));

const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const stubs = () => ({
  esc,
  presenceLine: p => ({ html: p && p.status === 'online' ? 'Online' : 'Offline', kind: 'x' }),
  presenceHtml: l => l.html,
  weekDays: p => p.overall.days,
  barsHtml: days => days.map(d => `<i>${d.tenths}</i>`).join(''),
  DOW: ['SUN', 'MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT'],
  dayStamp: () => false,
  icon: () => '<ic>',
  h1: t => (t / 10).toFixed(1) + ' h',
  tenthsH: t => (t / 10).toFixed(1),
  gartUrl: id => '/art/' + id,
  avatar: () => '<img>',
  sessionAvatar: () => ({}),
});
const load = extra => {
  const ctx = vm.createContext({ ...stubs(), ...extra });
  vm.runInContext(source, ctx);
  return ctx;
};
const { weekCardHtml } = load();

const days = tenths => ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map((dow, i) => ({ dow, date: '2026-12-2' + i, tenths: i ? 0 : tenths }));
const week = (tenths, games = []) => ({ days: days(tenths), tenths, label: '24 – 30 Dec', games, prev_tenths: 0 });
const client = (state, known) => ({ state, known, version: null });
const data = over => ({
  u: { handle: 'sam', display_name: 'Sam' },
  h: { me: { total_min: 600, tenths_7d: 0, client: client('not_connected', false) } },
  wk: week(0),
  mineP: { presence: { status: 'offline' }, overall: { tenths_7d: 0, total_min: 600 } },
  recentP: null,
  deviceOn: false,
  ...over,
});
const withClient = (state, known, over) => data({ h: { me: { total_min: 600, tenths_7d: 0, client: client(state, known) } }, ...over });
const text = html => html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

const NEVER = 'Install the app and your hours will show up here.';
const CLOSED = "Fraglink isn't running, so nothing is being tracked.";
const HINT = 'Open Fraglink from your Start menu or tray.';
const IDLE = 'Play a supported game to start tracking.';

function assertEmptyLayout(html) {
  assert.match(html, /class="yw week-empty"/);
  assert.doesNotMatch(html, /Hours per day|class="bars"|class="dl7"|Most played|No hours in the past 7 days|empty-note/);
  assert.match(html, /<div class="side">\s*<div class="appstat">/);
}

test('never connected: install message and a primary download button', () => {
  const html = weekCardHtml(data());
  assertEmptyLayout(html);
  assert.ok(text(html).includes(NEVER));
  assert.match(html, /<a class="btn pri" href="\/download">Download Fraglink<\/a>/);
  assert.ok(!text(html).includes(CLOSED) && !text(html).includes(IDLE));
});

test('connected before but not running: message, hint and no button', () => {
  for (const d of [withClient('not_connected', true), data({ deviceOn: true })]) {
    const html = weekCardHtml(d);
    assertEmptyLayout(html);
    assert.ok(text(html).includes(CLOSED) && text(html).includes(HINT));
    assert.doesNotMatch(html, /class="btn|\/download/);
  }
});

test('connected now with nothing played: play message and no button', () => {
  for (const state of ['connected', 'tracking']) {
    const html = weekCardHtml(withClient(state, true));
    assertEmptyLayout(html);
    assert.ok(text(html).includes(IDLE));
    assert.doesNotMatch(html, /class="btn|\/download|sdot off"><\/i><span>Desktop app/);
  }
});

test('presence beside the name is the real one in an empty state', () => {
  const html = weekCardHtml(withClient('connected', true, { mineP: { presence: { status: 'online' }, overall: { tenths_7d: 0 } } }));
  assert.match(html, /<i class="sdot"><\/i><span>Online<\/span>/);
});

test('a week with hours keeps the chart and Most played column', () => {
  const games = [{ game_id: 'wow', name: 'World of Warcraft', tenths: 25, seconds: 9000 }];
  const html = weekCardHtml(withClient('not_connected', false, { wk: week(25, games) }));
  assert.match(html, /class="yw"/);
  assert.match(html, /Hours per day/);
  assert.match(html, /class="bars"/);
  assert.match(html, /class="dl7"/);
  assert.match(html, /Most played · past 7 days/);
  assert.match(html, /World of Warcraft<\/span><span class="h">2\.5 h/);
  assert.ok(!text(html).includes(NEVER));
});

test('missing or failed data never pushes the download', () => {
  const cases = {
    'no weekly figure from any source': data({ h: { me: { total_min: 600, client: client('not_connected', false) } }, wk: null, mineP: null }),
    'no app state': data({ h: { me: { total_min: 600, tenths_7d: 0 } } }),
    'home without a viewer': data({ h: { me: null } }),
    'server that does not say whether the app was ever linked': withClient('not_connected', undefined),
    '/home/week failed, profile has the hours': data({ wk: null, mineP: { overall: { tenths_7d: 40, days: days(40) } } }),
    '/home/week and profile failed, /home has the hours': data({ wk: null, mineP: null, h: { me: { total_min: 600, tenths_7d: 40, client: client('not_connected', false) } } }),
  };
  for (const [name, d] of Object.entries(cases)) {
    const html = weekCardHtml(d);
    assert.doesNotMatch(html, /week-empty|Download Fraglink/, name);
    assert.match(html, /Hours per day/, name);
  }
  assert.match(weekCardHtml(cases['/home/week failed, profile has the hours']), /<b>4\.0<\/b>/);
});

test('names, range and app version are escaped', () => {
  const bad = '<img src=x onerror=alert(1)>';
  const html = weekCardHtml(data({
    u: { handle: 'a"b', display_name: bad },
    wk: { ...week(0), label: bad },
    h: { me: { total_min: 1, client: { state: 'not_connected', known: true, version: bad } } },
  }));
  assert.ok(!html.includes(bad));
  assert.match(html, /href="\/u\/a%22b"/);
});

test('the page column class .mid no longer sizes the card column', () => {
  assert.match(css, /\n\.yw \.mid\{width:auto;margin:0;min-width:0\}/);
  const phone = css.indexOf('.yw.week-empty .wk-act a.btn{width:100%;min-height:44px;align-self:stretch}');
  assert.ok(phone > css.indexOf('.yw.week-empty .wk-act a.btn{display:inline-flex'), 'phone rule must follow the desktop one');
  assert.match(css, /\.yw\.week-empty \.wk-act p\{margin:0;font-size:15px;line-height:1\.4/);
  assert.doesNotMatch(css, /wk-msg/);
});

/* ---------- live updates ---------- */
function harness() {
  const h = { token: 't1', now: 0, calls: [], queue: [], listeners: {}, cleared: false, html: null };
  const card = { contains: () => false, replaceWith: f => { h.html = f.html; h.replaced = (h.replaced || 0) + 1; } };
  const ctx = load({
    Date: class extends Date { static now() { return h.now; } },
    TZ: 'UTC',
    token: () => h.token,
    api: p => { h.calls.push(p); return new Promise((ok, no) => h.queue.push({ ok, no })); },
    loadIcons: async () => {},
    $: () => card,
    $$: () => [],
    onFriendsLive: fn => { h.event = fn; },
    syncPulse: () => {},
    setInterval: fn => { h.tick = fn; return 1; },
    clearInterval: () => { h.cleared = true; },
    document: {
      visibilityState: 'visible',
      addEventListener: (k, fn) => { h.listeners[k] = fn; },
      removeEventListener: k => { delete h.listeners[k]; },
      createElement: () => { const t = { content: {} }; Object.defineProperty(t, 'innerHTML', { set: v => { t.content.firstElementChild = { html: v }; } }); return t; },
    },
  });
  h.start = d => { h.data = d; ctx.watchWeekCard({}, d, ctx.weekCardHtml(d)); };
  h.later = () => { h.now += 61000; h.tick(); };
  h.settle = async v => { h.queue.shift().ok(v); for (let i = 0; i < 10; i++) await null; };
  return h;
}

test('the card follows the app connecting and hours arriving', async () => {
  const h = harness();
  h.start(data());
  h.later();
  await h.settle({ ...week(0), client: client('connected', true) });
  await h.settle({ presence: { status: 'online' }, overall: { total_min: 600 } });
  assert.ok(text(h.html).includes(IDLE));
  h.later();
  await h.settle({ ...week(5), client: client('tracking', true) });
  await h.settle({ presence: { status: 'online' }, overall: { total_min: 630 } });
  assert.match(h.html, /Hours per day/);
  h.later();
  await h.settle({ ...week(5), client: client('tracking', true) });
  await h.settle({ presence: { status: 'online' }, overall: { total_min: 630 } });
  assert.equal(h.replaced, 2, 'unchanged data must not redraw the card');
  // presence changing on its own still updates the card
  h.later();
  await h.settle({ ...week(5), client: client('tracking', true) });
  await h.settle({ presence: { status: 'away' }, overall: { total_min: 630 } });
  assert.equal(h.replaced, 3, 'a presence change redraws the card');
});

test('one refresh at a time, and a failed one leaves the card alone', async () => {
  const h = harness();
  h.start(data());
  h.later();
  h.now += 16000;
  h.event();
  h.listeners.visibilitychange();
  assert.equal(h.calls.length, 1);
  h.queue.shift().no(new Error('offline'));
  for (let i = 0; i < 10; i++) await null;
  assert.equal(h.replaced, undefined);
});

test('a late answer is dropped once a newer refresh has started', async () => {
  const h = harness();
  h.start(data());
  h.later();
  h.later();
  assert.equal(h.calls.length, 2);
  const slow = h.queue.shift();
  await h.settle({ ...week(0), client: client('connected', true) });
  await h.settle({ presence: { status: 'online' }, overall: {} });
  slow.ok({ ...week(0), client: client('not_connected', false) });
  for (let i = 0; i < 10; i++) await null;
  assert.ok(text(h.html).includes(IDLE));
  assert.equal(h.replaced, 1);
});

test('signing out or switching account stops the updates', async () => {
  const h = harness();
  h.start(data());
  h.later();
  h.token = 't2';
  await h.settle({ ...week(9), client: client('connected', true) });
  assert.equal(h.replaced, undefined);
  h.later();
  assert.equal(h.calls.length, 1);
  assert.ok(h.cleared);
  assert.equal(h.listeners.visibilitychange, undefined);
});
