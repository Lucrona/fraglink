'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const assets = path.join(__dirname, '..', 'static', 'assets');
const app = fs.readFileSync(path.join(assets, 'app.js'), 'utf8');
const source = app.slice(app.indexOf('function weekEmptyNote'), app.indexOf('function homeFriendOrder'));

const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const stubs = () => ({
  esc,
  presenceLine: p => ({ html: p && p.status === 'online' ? 'Online' : 'Offline', title: '' }),
  presenceMark: () => '',
  isUnlisted: () => false,
  gameLink: (id, n) => esc(n),
  iconLink: () => '<ic>',
  h1: t => (t / 10).toFixed(1) + ' h',
  gartUrl: id => '/art/' + id,
  avatar: () => '<img>',
});
const load = extra => {
  const ctx = vm.createContext({ ...stubs(), ...extra });
  vm.runInContext(source, ctx);
  return ctx;
};
const { yourWeekHtml } = load();

const days = seconds => ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map((dow, i) => ({ dow, label: dow + ' 2' + i, seconds: i ? 0 : seconds, tenths: i ? 0 : Math.round(seconds / 360), hm: '1h' }));
const week = (seconds, client, games = []) => ({ days: days(seconds), seconds, tenths: Math.round(seconds / 360), prev_tenths: 0, label: '24 – 30 Dec', games, client });
const client = (state, known) => ({ state, known, version: null });
const u = { handle: 'sam', display_name: 'Sam' };
const me = c => ({ me: { total_min: 600, client: c } });
const online = { presence: { status: 'online' } };
const card = (wk, h = me(), p = online) => yourWeekHtml(u, h, wk, p);
const note = html => html.split('<div class="none">')[1].split('</div>')[0];

const NEVER = 'Install the app and your hours will show up here.';
const CLOSED = "Fraglink isn't running, so nothing is being tracked.";
const HINT = 'Open Fraglink from your Start menu or tray.';
const IDLE = 'Play a supported game to start tracking.';

test('never connected: install message and a download link', () => {
  const n = note(card(week(0, client('not_connected', false))));
  assert.ok(n.includes(NEVER));
  assert.match(n, /<a href="\/download">Download Fraglink<\/a>/);
});

test('connected before but not running: message and hint, no download', () => {
  const n = note(card(week(0, client('not_connected', true))));
  assert.ok(n.includes(CLOSED) && n.includes(HINT));
  assert.doesNotMatch(n, /\/download/);
});

test('connected now with nothing played: play message, no download', () => {
  for (const state of ['connected', 'tracking']) {
    const n = note(card(week(0, client(state, true))));
    assert.equal(n, IDLE);
  }
});

test('a week with hours shows the chart and no empty note', () => {
  const games = [{ game_id: 'wow', name: 'World of Warcraft', tenths: 25, seconds: 9000 }];
  const html = card(week(9000, client('not_connected', false), games));
  assert.equal(note(html), '');
  assert.match(html, /World of Warcraft/);
  assert.match(html, /2\.5 h/);
});

test('missing data never pushes the download', () => {
  for (const [c, h] of [[undefined, me()], [undefined, { me: null }], [client('not_connected', undefined), me()]]) {
    assert.doesNotMatch(card(week(0, c), h), /\/download/);
  }
});

test('/home has the app state when /home/week does not', () => {
  assert.ok(note(card(week(0), me(client('connected', true)))).includes(IDLE));
});

test('names, range and day labels are escaped', () => {
  const bad = '<img src=x onerror=alert(1)>';
  const wk = week(0, client('not_connected', true));
  wk.label = bad;
  wk.days[0].label = bad;
  const html = yourWeekHtml({ handle: 'a"b', display_name: bad }, me(), wk, online);
  assert.ok(!html.includes(bad));
  assert.ok(!html.includes('a"b'));
});

/* ---------- live updates ---------- */
function harness() {
  const h = { token: 't1', now: 0, calls: [], queue: [], listeners: {}, cleared: false, html: null, replaced: 0 };
  const box = { contains: () => false, set outerHTML(v) { h.html = v; h.replaced++; } };
  const ctx = load({
    Date: class extends Date { static now() { return h.now; } },
    TZ: 'UTC',
    token: () => h.token,
    api: p => { h.calls.push(p); return new Promise((ok, no) => h.queue.push({ ok, no })); },
    loadIcons: async () => {},
    $: s => s === '#h42-in .yw' ? box : null,
    $$: () => [],
    wkTips: () => {},
    onFriendsLive: fn => { h.event = fn; },
    setInterval: fn => { h.tick = fn; return 1; },
    clearInterval: () => { h.cleared = true; },
    document: {
      visibilityState: 'visible',
      addEventListener: (k, fn) => { h.listeners[k] = fn; },
      removeEventListener: k => { delete h.listeners[k]; },
    },
  });
  const flush = async () => { for (let i = 0; i < 10; i++) await null; };
  h.start = () => ctx.watchYourWeek(u, me(), ctx.yourWeekHtml(u, me(), week(0, client('not_connected', false)), online));
  h.later = () => { h.now += 61000; h.tick(); };
  h.answer = async (wk, p = online) => { h.queue.shift().ok(wk); h.queue.shift().ok(p); await flush(); };
  h.flush = flush;
  return h;
}

test('the card follows the app connecting and hours arriving, and only redraws on change', async () => {
  const h = harness();
  h.start();
  h.later();
  await h.answer(week(0, client('connected', true)));
  assert.ok(h.html.includes(IDLE));
  h.later();
  await h.answer(week(1800, client('tracking', true)));
  assert.equal(note(h.html), '');
  h.later();
  await h.answer(week(1800, client('tracking', true)));
  assert.equal(h.replaced, 2, 'unchanged data must not redraw the card');
});

test('one refresh at a time, and a failed one leaves the card alone', async () => {
  const h = harness();
  h.start();
  h.later();
  h.now += 16000;
  h.event();
  h.listeners.visibilitychange();
  assert.equal(h.calls.length, 2, 'one week and one profile request');
  h.queue.shift().no(new Error('offline'));
  h.queue.shift().no(new Error('offline'));
  await h.flush();
  assert.equal(h.replaced, 0);
});

test('a late answer is dropped once a newer refresh has started', async () => {
  const h = harness();
  h.start();
  h.later();
  h.later();
  assert.equal(h.calls.length, 4);
  const slow = h.queue.splice(0, 2);
  await h.answer(week(0, client('connected', true)));
  slow[0].ok(week(0, client('not_connected', false)));
  slow[1].ok(online);
  await h.flush();
  assert.ok(h.html.includes(IDLE));
  assert.equal(h.replaced, 1);
});

test('signing out or switching account stops the updates', async () => {
  const h = harness();
  h.start();
  h.later();
  h.token = 't2';
  await h.answer(week(3600, client('connected', true)));
  assert.equal(h.replaced, 0);
  h.later();
  assert.equal(h.calls.length, 2);
  assert.ok(h.cleared);
  assert.equal(h.listeners.visibilitychange, undefined);
});
