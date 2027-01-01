'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const assets = path.join(__dirname, '..', 'static', 'assets');
const app = fs.readFileSync(path.join(assets, 'app.js'), 'utf8');
const motion = fs.readFileSync(path.join(assets, 'motion.css'), 'utf8');
const between = (a, b) => app.slice(app.indexOf(a), app.indexOf(b));
const tick = async () => { for (let i = 0; i < 20; i++) await null; };

/* The status watcher on a fake page: a clock, one timer, visibility and the friends socket. */
function harness(relation, initial = { status: 'online' }) {
  const h = { now: 1e9, calls: [], queue: [], listeners: {}, timer: null, visibility: 'visible', token: 't' };
  const el = {
    isConnected: true, offsetHeight: 20, style: {}, innerHTML: '', className: '', title: '',
    contains: () => false, removeAttribute: () => { el.title = ''; },
  };
  const ctx = vm.createContext({
    Date: class extends Date { static now() { return h.now; } },
    token: () => h.token,
    $: s => (s === 'a' ? null : el),
    location: { pathname: '/u/Bob' },
    innerWidth: 1000,
    document: {
      get visibilityState() { return h.visibility; }, activeElement: null,
      addEventListener: (k, fn) => { h.listeners[k] = fn; }, removeEventListener: k => { delete h.listeners[k]; },
    },
    addEventListener: (k, fn) => { h.listeners[k] = fn; }, removeEventListener: k => { delete h.listeners[k]; },
    // the icon wait is its own timer; the other one is the watcher's tick
    setTimeout: (fn, ms) => { if (ms === 3000) h.iconTimer = fn; else { h.timer = fn; h.due = h.now + ms; } return 1; }, clearTimeout: () => { h.timer = null; },
    api: p => { h.calls.push(p); return new Promise((ok, no) => h.queue.push({ ok, no })); },
    loadIcons: () => (h.iconsHang ? new Promise(() => {}) : Promise.resolve()), syncPulse: () => {},
    renderHeader: () => {},
    presenceLine: p => ({ html: p.game_name || ctx.listenText(p) || p.status, title: '', kind: 'x' }),
    presenceMark: () => '', presenceHtml: l => l.html,
  });
  // the real listener registry
  vm.runInContext(between('const LIVE_FRIENDS', 'function applyFriendsSnapshot'), ctx);
  vm.runInContext(between('function listenText', 'function listenOf'), ctx);
  vm.runInContext(between("/* The profile header's status line. */", 'function genreParts'), ctx);
  const start = () => ctx.watchProfileStatus({}, { handle: 'bob', relation, presence: initial }, h.onShow);
  start();
  h.start = start;
  h.el = el;
  h.wait = async ms => { h.now += ms; const fn = h.timer; h.timer = null; if (fn) fn(); await tick(); };
  // fires the tick when it is actually due, unlike wait
  h.next = async () => { const fn = h.timer; h.now = h.due; h.timer = null; fn(); await tick(); };
  h.answer = async presence => { h.queue.shift().ok({ presence }); await tick(); };
  h.show = async v => { h.visibility = v; h.listeners.visibilitychange(); await tick(); };
  h.run = code => vm.runInContext(code, ctx);
  h.listening = () => h.run('LIVE_FRIENDS._onChange.length');
  h.watch = who => ctx.watchProfileStatus({}, { handle: 'bob', relation: who, presence: { status: 'online' } });
  h.friend = async presence => {
    h.run(`LIVE_FRIENDS.list = ${JSON.stringify({ friends: [{ handle: 'bob', presence }] })}; friendsLiveNotify()`);
    await tick();
  };
  return h;
}

test('everyone else asks every 30 s, only while the tab is visible', async () => {
  const h = harness('public');
  await h.wait(30000);
  assert.deepEqual(h.calls, ['/users/bob/presence']);
  await h.answer({ status: 'online', game_name: 'Hades' });
  assert.equal(h.el.innerHTML, 'Hades');
  assert.equal(h.listening(), 0);
  await h.show('hidden');
  assert.equal(h.timer, null, 'nothing is scheduled while hidden');
  h.now += 600000;
  await h.show('visible');
  assert.equal(h.calls.length, 2);
});

test('a slow answer does not skip the next poll, signed in or out', async () => {
  for (const signedIn of ['t', null]) {
    const h = harness('public');
    h.token = signedIn;
    h.start();
    const sent = [];
    for (let i = 0; i < 4; i++) {
      await h.next();
      assert.equal(h.calls.length, i + 1);
      sent.push(h.now);
      h.now += 5000;
      await h.answer({ status: 'online' });
    }
    assert.deepEqual(sent.map(t => t - sent[0]), [0, 30000, 60000, 90000]);
  }
});

test('a poll sent between ticks moves the next tick, so the gap stays 30 s', async () => {
  const h = harness('public');
  await h.next();
  h.now += 10000;
  await h.show('hidden');
  await h.show('visible'); // heard while the first is in flight
  h.now += 10000;
  await h.answer({ status: 'online' }); // asks again at once
  assert.equal(h.calls.length, 2);
  const sent = h.now;
  h.now += 2000;
  await h.answer({ status: 'online' });
  await h.next();
  assert.equal(h.calls.length, 3);
  assert.equal(h.now - sent, 30000);
});

test('a friend asks when the socket says something changed, and never loses a change', async () => {
  const h = harness('friend');
  await h.friend({ status: 'online' });
  await h.wait(30000);
  assert.equal(h.calls.length, 0, 'no 30 s polling for a friend');
  await h.friend({ status: 'online', game_id: 'a' });
  await h.friend({ game_id: 'a', status: 'online' }); // same thing, keys in another order
  await h.friend({ status: 'online', game_id: 'b' }); // while the first request is in flight
  assert.equal(h.calls.length, 1);
  await h.answer({ status: 'online', game_name: 'A' });
  assert.equal(h.calls.length, 2, 'asks again for what it heard meanwhile');
  await h.answer({ status: 'online', game_name: 'B' });
  assert.equal(h.el.innerHTML, 'B');
  await h.show('hidden');
  await h.friend({ status: 'offline' });
  assert.equal(h.calls.length, 2);
  await h.show('visible');
  assert.equal(h.calls.length, 3);
});

test('a request that never settles does not stop the polling, and its late answer is ignored', async () => {
  const h = harness('public');
  await h.wait(30000);
  await h.wait(30000);
  await h.wait(30000);
  assert.equal(h.calls.length, 3);
  const [first, , third] = h.queue;
  third.ok({ presence: { status: 'online', game_name: 'New' } });
  await tick();
  first.ok({ presence: { status: 'online', game_name: 'Old' } });
  await tick();
  assert.equal(h.el.innerHTML, 'New');
});

test('a friend\'s hung request is asked again without waiting for the slow check', async () => {
  const h = harness('friend');
  await h.friend({ status: 'online' });
  await h.friend({ status: 'away' });
  assert.equal(h.calls.length, 1);
  await h.wait(30000);
  assert.equal(h.calls.length, 2);
  await h.answer({ status: 'online' }); // the hung one, too late to count
  await h.answer({ status: 'away' });
  assert.equal(h.el.innerHTML, 'away');
  await h.wait(30000);
  assert.equal(h.calls.length, 2, 'back to the slow check');
});

test('an icon fetch that never settles delays neither the words nor the polling', async () => {
  const h = harness('public');
  h.iconsHang = true;
  await h.wait(30000);
  await h.answer({ status: 'online', game_id: 'a', game_name: 'A' });
  h.iconTimer();
  await tick();
  assert.equal(h.el.innerHTML, 'A');
  await h.wait(30000);
  assert.equal(h.calls.length, 2);
});

test('the first friends snapshot notices a track that started, stopped or changed', async () => {
  const on = (track, artist = 'X') => ({ status: 'online', listening_to: { track, artist } });
  const off = { status: 'online' };
  for (const [page, snapshot, asks] of [
    [off, on('a'), 1], [on('a'), off, 1], [on('a'), on('b'), 1], [on('a'), on('a', 'Y'), 1],
    [on('a'), on('a'), 0], [off, off, 0],
    // a game hides the track, so a different one changes nothing on the line
    [{ ...on('a'), game_id: 'g', game_name: 'G' }, { ...on('b'), game_id: 'g', game_name: 'G' }, 0],
  ]) {
    const h = harness('friend', page);
    await h.friend(snapshot);
    assert.equal(h.calls.length, asks, JSON.stringify([page, snapshot]));
  }
});

test('a profile that turns private or disappears is cleared without collapsing the line', async () => {
  const h = harness('public');
  await h.wait(30000);
  await h.answer(null);
  assert.equal(h.el.style.visibility, 'hidden');
  assert.equal(h.el.innerHTML, '');
  assert.equal(h.el.style.minHeight, '20px');
  await h.wait(30000);
  h.queue.shift().no(Object.assign(new Error('gone'), { status: 404 }));
  await tick();
  await h.wait(30000);
  assert.equal(h.calls.length, 2, 'stops after a 404');
  assert.deepEqual(Object.keys(h.listeners), []);
});

test('leaving the profile or signing out stops the watcher', async () => {
  for (const leave of [h => { h.el.isConnected = false; }, h => { h.token = null; }]) {
    const h = harness('public');
    leave(h);
    await h.wait(30000);
    assert.equal(h.calls.length, 0);
    assert.deepEqual(Object.keys(h.listeners), []);
  }
});

test('a stopped watcher takes its friends listener with it, and only its own', async () => {
  const h = harness('friend');
  h.watch('friend');
  h.watch('friend');
  assert.equal(h.listening(), 1, 'one listener after visiting several profiles');
  h.watch('public');
  assert.equal(h.listening(), 0);

  // stopping from inside a notify must not skip the listener after it
  h.watch('friend');
  h.run('var others = 0; onFriendsLive(() => { others++; })');
  h.el.isConnected = false;
  await h.friend({ status: 'offline' });
  assert.equal(h.run('others'), 1);
  assert.equal(h.listening(), 1);
});

test('the watcher hands each presence it shows to Recent activity, including a cleared one', async () => {
  const h = harness('public');
  const seen = [];
  h.onShow = next => seen.push(next && (next.game_name || next.status));
  h.start();
  for (const [presence, shown] of [[{ status: 'online', game_name: 'Hades' }, 'Hades'], [{ status: 'online' }, 'online'], [null, null]]) {
    await h.wait(30000);
    await h.answer(presence);
    assert.equal(seen.at(-1), shown);
  }
});

test('only the Now row of Recent activity follows the presence', () => {
  const src = between('/* Recent activity\'s "Now" row', '/* Keeps that line, and onShow');
  /* Just enough of a panel: the Now row, whether other rows exist, and the empty message. */
  const panel = (retro, others, empty) => ({
    now: '', others, empty, writes: 0, dataset: {}, closest: sel => (retro && sel === '.retro' ? {} : null),
    insertAdjacentHTML(where, html) {
      assert.equal(where, 'afterbegin');
      this.writes++;
      if (html.includes('data-now')) this.now = html; else this.empty += html;
    },
  });
  const ctx = vm.createContext({
    document: { activeElement: null },
    isUnlisted: g => !g || g === 'unlisted', gameLink: (id, n) => n, iconLink: () => '<i></i>', since: () => '5m', durShort: () => '5m',
    $: (s, box) => {
      if (s === '.ma-row, .empty') return box.others || box.now || box.empty ? {} : null;
      return box.empty ? { remove: () => { box.empty = ''; } } : null;
    },
    $$: (s, box) => {
      if (s === '.mact') return box.panels;
      return s === '[data-now]' && box.now ? [{ remove: () => { box.now = ''; } }] : [];
    },
  });
  ctx.Array = Array;
  vm.runInContext(src.replace('old.flatMap(el => $$("a", el))', '[]'), ctx);
  const wide = panel(true, false, '<span class="empty">x</span>'), phone = panel(false, true, '');
  const sync = pres => ctx.syncNowRows({ panels: [wide, phone] }, pres, 'Nothing yet.');
  const hades = { status: 'online', game_id: 'a', game_name: 'Hades', session_started_at: 'x' };
  const celeste = { status: 'online', game_id: 'b', game_name: 'Celeste' };

  sync(hades);
  assert.match(wide.now, /Playing Hades now <span class="ma-tm">for 5m/);
  assert.match(phone.now, /class="ai ma-row" data-now>.*Playing <b>Hades<\/b>/);
  assert.equal(wide.empty, '', 'the empty message goes when the row arrives');
  sync({ ...hades });
  assert.equal(wide.writes, 1, 'an unchanged row is left alone');
  sync(celeste);
  assert.match(wide.now, /Celeste/);
  assert.doesNotMatch(wide.now + phone.now, /Hades/);

  // the server strips a hidden game, and an offline or private presence has none either
  for (const gone of [{ status: 'online' }, { status: 'offline', game_name: 'Hades' }, null]) {
    sync(celeste);
    sync(gone);
    assert.equal(wide.now + phone.now, '', JSON.stringify(gone));
    assert.match(wide.empty, /Nothing yet\./);
    assert.equal(phone.empty, '', 'no empty message beside other rows');
  }
});

test('a panel that loaded empty never gets a second empty message', () => {
  const src = between('/* Recent activity\'s "Now" row', '/* Keeps that line, and onShow');
  for (const first of [{ status: 'online' }, { status: 'offline' }, null]) {
    const box = { empty: 1, now: 0, dataset: {}, closest: () => null,
      insertAdjacentHTML(where, html) { if (html.includes('data-now')) this.now++; else this.empty++; } };
    const ctx = vm.createContext({
      document: { activeElement: null },
      isUnlisted: () => false, gameLink: (id, n) => n, iconLink: () => '', since: () => '5m', durShort: () => '5m',
      $: s => {
        if (s === '.empty') return box.empty ? { remove: () => { box.empty--; } } : null;
        return box.now || (s.includes('.empty') && box.empty) ? {} : null;
      },
      $$: s => {
        if (s === '.mact') return [box];
        return s === '[data-now]' && box.now ? [{ remove: () => { box.now = 0; } }] : [];
      },
    });
    vm.runInContext(src.replace('old.flatMap(el => $$("a", el))', '[]'), ctx);
    const sync = pres => ctx.syncNowRows({}, pres, 'Nothing yet.');
    sync(first);
    assert.equal(box.empty, 1, JSON.stringify(first));
    sync({ status: 'online', game_id: 'a', game_name: 'Hades' });
    assert.deepEqual([box.empty, box.now], [0, 1]);
    sync(first);
    assert.deepEqual([box.empty, box.now], [1, 0]);
  }
});

/* Enough of a Recent activity panel for the Now row and the cap: labels and rows in order. */
function panel({ cap, retro, days }) {
  const node = (cls, now) => ({
    cls, now, hidden: false, extra: false,
    classList: { contains: c => cls === c },
    matches: s => s === '[data-now]' && !!now,
    toggleAttribute(name, on) { assert.equal(name, 'data-extra'); this.extra = on; },
    remove() { box.els.splice(box.els.indexOf(this), 1); },
  });
  const more = { dataset: {}, parentNode: { hidden: false } };
  const link = { parentNode: { hidden: false } };
  const box = {
    more, link, retro, dataset: cap ? { cap: String(cap) } : {}, els: [],
    closest: s => (s === 'section' ? box : retro ? {} : null),
    insertAdjacentHTML(where, html) {
      const add = [...html.matchAll(/class="[^"]*\b(ma-day|ma-row)" data-now/g)].map(m => node(m[1], true));
      assert.equal(add.length, 2);
      box.els.unshift(...add);
    },
    /* what a viewer sees, e.g. "Now * Today 0 1" */
    seen: () => box.els.filter(e => !e.hidden).map(e => (e.cls === 'ma-day' ? (e.now ? 'Now' : e.day) : e.now ? '*' : e.n)).join(' '),
    control: () => !(retro ? more : link).parentNode.hidden,
  };
  let n = 0;
  for (const [day, count] of days) {
    box.els.push(Object.assign(node('ma-day'), { day }));
    for (let i = 0; i < count; i++) box.els.push(Object.assign(node('ma-row'), { n: n++ }));
  }
  const ctx = vm.createContext({
    document: { activeElement: null },
    isUnlisted: () => false, gameLink: (id, name) => name, iconLink: () => '', since: () => '5m', durShort: () => '5m',
    $: (s, root) => {
      if (s === '[data-actmore]') return retro ? more : null;
      if (s === '[data-actlink]') return retro ? null : link;
      if (s === '.ma-row[data-now]') return root.els.find(e => e.now && e.cls === 'ma-row') || null;
      if (s === '.empty') return null;
      return root.els.find(e => e.cls === 'ma-row') || null;
    },
    $$: (s, root) => {
      if (s === '.mact') return [box];
      if (s === '[data-now]') return box.els.filter(e => e.now);
      return s === 'a' ? [] : root.els.slice();
    },
  });
  vm.runInContext(between('/* Recent activity\'s "Now" row', '/* The banner art and the Games table'), ctx);
  box.sync = pres => ctx.syncNowRows({}, pres, 'Nothing yet.');
  box.cap = () => ctx.capActivity(box);
  box.cap();
  return box;
}

test('the Now row coming and going keeps the activity cap, its day labels and See more right', () => {
  const on = { status: 'online', game_id: 'a', game_name: 'Hades' }, off = { status: 'online' };
  // [cap, days, without Now, control, with Now, control]
  for (const [cap, days, without, c1, withNow, c2] of [
    [4, [['Today', 3], ['Monday', 2]], 'Today 0 1 2 Monday 3', true, 'Now * Today 0 1 2', true],
    [6, [['Today', 3], ['Monday', 2]], 'Today 0 1 2 Monday 3 4', false, 'Now * Today 0 1 2 Monday 3 4', false],
    [6, [['Today', 3], ['Monday', 3]], 'Today 0 1 2 Monday 3 4 5', false, 'Now * Today 0 1 2 Monday 3 4', true],
    [4, [['Today', 4]], 'Today 0 1 2 3', false, 'Now * Today 0 1 2', true],
  ]) {
    for (const retro of [false, true]) {
      const box = panel({ cap, retro, days });
      for (const [pres, seen, control] of [[off, without, c1], [on, withNow, c2], [off, without, c1], [null, without, c1], [on, withNow, c2]]) {
        box.sync(pres);
        assert.deepEqual([box.seen(), box.control()], [seen, control], `cap ${cap} retro ${retro}`);
      }
    }
  }
});

test('an expanded desktop list stays expanded while the Now row comes and goes', () => {
  const box = panel({ cap: 4, retro: true, days: [['Today', 4]] });
  assert.equal(box.control(), false);
  box.sync({ status: 'online', game_id: 'a', game_name: 'Hades' });
  box.more.dataset.open = '1';
  box.cap();
  assert.equal(box.seen(), 'Now * Today 0 1 2 3');
  box.sync({ status: 'online' });
  assert.deepEqual([box.seen(), box.control()], ['Today 0 1 2 3', false]);
  box.sync({ status: 'online', game_id: 'b', game_name: 'Celeste' });
  assert.deepEqual([box.seen(), box.control()], ['Now * Today 0 1 2 3', true]);
});

test('the Activity tab shows every row, and only the two capped lists have a cap', () => {
  const box = panel({ cap: 0, retro: false, days: [['Today', 9], ['Monday', 9]] });
  box.sync({ status: 'online', game_id: 'a', game_name: 'Hades' });
  assert.equal(box.els.filter(e => e.hidden).length, 0);
  assert.match(app, /const actCap = \(\) => 6;/);
  assert.match(app, /const ACT_CAP = 12;/);
  assert.equal((app.match(/data-cap="/g) || []).length, 2);
  assert.match(app, /\$\$\("\.mact", root\)\.forEach\(capActivity\);/);
});

/* The banner and Games table helpers, with the server's answer to "what is still listed" queued. */
function follower() {
  const h = { asks: [], queue: [], writes: 0 };
  const ctx = vm.createContext({
    GPAGE: 50, TZ: 'UTC', encodeURIComponent,
    isUnlisted: g => !g || g === 'unlisted',
    gartUrl: id => (id && id !== 'unlisted' ? `/art/${id}` : null),
    lastPlayed: at => at || '-',
    tableValue: v => (v === '–' || v === '-') ? '<span class="table-empty">' + v + '</span>' : v,
    api: p => { h.asks.push(p); return new Promise((ok, no) => h.queue.push({ ok, no })); },
    $$: (s, root) => (s === '[data-last]' ? root.last || [] : root.cells),
    mpSub: (g, week) => [week ? `${g.total_min}m total` : '', g.last_played_at].filter(Boolean).join(' · '),
  });
  vm.runInContext(between('/* The banner art and the Games table', '/* Keeps that line, and onShow'), ctx);
  h.start = (pres, main) => {
    const banner = ctx.profileBanner('bob', pres, main);
    let css = `url(${banner.url()})`;
    banner.attach({ style: { set backgroundImage(v) { css = v; h.writes++; }, get backgroundImage() { return css; } } });
    h.art = () => css;
    return banner;
  };
  h.answer = async games => { h.queue.shift().ok({ games }); await tick(); };
  h.ctx = ctx;
  return h;
}
const playing = id => ({ status: 'online', game_id: id, game_name: id });
const HERO = 'url(/assets/hero-fraglink.webp)';

test('the banner follows the shown game and falls back to the main game once it is confirmed', async () => {
  const h = follower(), banner = h.start(playing('a'), { game_id: 'main' });
  banner.show(playing('a'));
  assert.equal(h.writes, 0, 'an unchanged banner is left alone');
  banner.show(playing('b'));
  assert.equal(h.art(), 'url(/art/b)');
  assert.equal(h.asks.length, 0, 'one live game to another asks nothing');
  for (const gone of [{ status: 'online' }, { ...playing('b'), status: 'offline' }, playing('unlisted')]) {
    banner.show(playing('b'));
    banner.show(gone);
    assert.equal(h.art(), HERO, 'the cached main game waits for the answer');
    banner.show(gone);
    assert.equal(h.art(), HERO);
    assert.equal(h.asks.length, 1, 'unchanged polls ask nothing');
    await h.answer([{ game_id: 'main' }]);
    assert.equal(h.art(), 'url(/art/main)', JSON.stringify(gone));
    banner.show(gone);
    assert.equal(h.asks.length, 1);
    h.asks.length = 0;
  }
});

test('a main game hidden while another is played does not come back', async () => {
  for (const after of [{ status: 'online' }, { status: 'offline' }, playing('unlisted')]) {
    const h = follower(), banner = h.start(playing('b'), { game_id: 'a' });
    banner.show(after);
    assert.equal(h.art(), HERO);
    assert.match(h.asks[0], /^\/users\/bob\/profile\?show=games&/);
    await h.answer([{ game_id: 'a', listed: false }, { game_id: 'c' }]);
    assert.equal(h.art(), 'url(/art/c)', JSON.stringify(after));
  }
  const h = follower(), banner = h.start(playing('b'), { game_id: 'a' });
  banner.show({ status: 'online' });
  h.queue.shift().no(new Error('gone'));
  await tick();
  banner.show({ status: 'online' });
  assert.equal(h.art(), HERO, 'a failed check shows no game');
  assert.equal(h.asks.length, 1);
  banner.show(playing('b'));
  banner.show({ status: 'online' });
  await h.answer([{ game_id: 'a' }]);
  assert.equal(h.art(), 'url(/art/a)', 'the next switch asks again');
});

test('a hidden main game does not stay in the banner', async () => {
  const h = follower(), banner = h.start(playing('a'), { game_id: 'a' });
  banner.show({ status: 'online' });
  await h.answer([{ game_id: 'x', listed: false }, { game_id: 'b' }]);
  assert.equal(h.art(), 'url(/art/b)');

  banner.show(playing('c'));
  assert.equal(h.art(), 'url(/art/c)');
  banner.show({ status: 'online' });
  await h.answer([]);
  assert.equal(h.art(), HERO);
  banner.show(null);
  assert.equal(h.art(), HERO);
});

test('quitting the main game shows the default art until it is confirmed still listed', async () => {
  const h = follower(), banner = h.start(playing('a'), { game_id: 'a' });
  banner.show({ status: 'online' });
  assert.equal(h.art(), HERO, 'it may have been hidden while being played');
  banner.show({ status: 'online' });
  assert.equal(h.art(), HERO, 'and stays off while the check hangs');
  assert.equal(h.asks.length, 1);
  await h.answer([{ game_id: 'a' }]);
  assert.equal(h.art(), 'url(/art/a)');

  banner.show(playing('a'));
  banner.show({ status: 'online' });
  h.queue.shift().no(new Error('gone'));
  await tick();
  assert.equal(h.art(), HERO, 'a failed check keeps the default art');

  banner.show(playing('a'));
  banner.show({ status: 'online' });
  banner.show(playing('a'));
  banner.show({ status: 'offline' });
  const [old, latest] = h.queue;
  latest.no(new Error('gone'));
  await tick();
  old.ok({ games: [{ game_id: 'a' }] });
  await tick();
  assert.equal(h.art(), HERO, 'a superseded answer does not bring it back');
});

test('revoked access shows the default art, unlike going offline', async () => {
  for (const shown of [{ status: 'offline' }, playing('b'), playing('main')]) {
    const h = follower(), banner = h.start(shown, { game_id: 'main' });
    banner.show(null);
    assert.equal(h.art(), HERO, JSON.stringify(shown));
    banner.show(null);
    assert.equal(h.asks.length, 0);
    // access returns: the main game shows again only once the server still lists it
    banner.show({ status: 'offline' });
    assert.equal(h.art(), HERO);
    await h.answer([{ game_id: 'main' }]);
    assert.equal(h.art(), 'url(/art/main)');
  }

  const h = follower(), banner = h.start(playing('a'), { game_id: 'a' });
  banner.show({ status: 'offline' });
  banner.show(null);
  await h.answer([{ game_id: 'a' }]);
  assert.equal(h.art(), HERO, 'a late answer does not restore the art');
});

test('the Games table marks only the shown game as Now', () => {
  const h = follower();
  const cell = (id, at) => ({ dataset: { played: id, at }, innerHTML: at || '-' });
  const root = { cells: [cell('a', 'Mon'), cell('b', '')] };
  const text = pres => { h.ctx.syncPlayedCells(root, pres, { at: (id, last) => last }); return root.cells.map(c => c.innerHTML.replace(/<[^>]*>/g, '')); };
  assert.deepEqual(text(playing('a')), ['Now', '-']);
  assert.deepEqual(text(playing('b')), ['Mon', 'Now']);
  for (const gone of [{ status: 'online' }, { ...playing('a'), status: 'offline' }, null]) assert.deepEqual(text(gone), ['Mon', '-']);
});

test('the shared unlisted id marks no row as Now, while a real id still does', () => {
  const h = follower();
  const cell = (id, at) => ({ dataset: { played: id, at }, innerHTML: at });
  const root = { cells: [cell('unlisted', 'Mon'), cell('unlisted', 'Tue'), cell('real', 'Wed')] };
  const text = pres => { h.ctx.syncPlayedCells(root, pres, { at: (id, last) => last }); return root.cells.map(c => c.innerHTML.replace(/<[^>]*>/g, '')); };
  assert.deepEqual(text(playing('unlisted')), ['Mon', 'Tue', 'Wed']);
  assert.deepEqual(text(playing('real')), ['Mon', 'Tue', 'Now'], 'the owner sees real ids');
});

test('an unlisted game starting or ending asks for no dates', () => {
  const h = playedPage({ status: 'online' });
  assert.deepEqual(h.see(playing('unlisted')), loaded);
  h.see({ status: 'online' });
  assert.equal(h.asks.length, 0);
});

/* Games table cells and Most played rows, followed through presences the way the page does it,
   with the server's answers to the date refresh queued. */
const OLD = '2026-12-01T00:00:00Z', ENDED = '2027-01-01T03:00:00Z';
function playedPage(first) {
  const h = follower();
  h.here = true;
  h.now = Date.parse('2027-01-01T12:00:00Z'); // hours after ENDED, as after a hidden tab
  h.ctx.Date = class extends Date { constructor(...a) { super(...(a.length ? a : [h.now])); } static now() { return h.now; } };
  const cell = dataset => {
    let html = '';
    return { dataset, writes: 0, get innerHTML() { return html; }, set innerHTML(v) { html = v; this.writes++; } };
  };
  const root = {
    cells: ['a', 'b'].map(id => cell({ played: id, at: OLD })),
    last: [cell({ last: 'a', at: OLD }), cell({ last: 'a', at: OLD, total: '90', week: '1' }), cell({ last: 'b', at: '' })],
  };
  let shown = first;
  const draw = () => h.ctx.syncPlayedCells(root, shown, played);
  const played = h.ctx.playedTracker('bob', first, () => h.here, () => draw());
  const text = () => [...root.cells, ...root.last].map(c => c.innerHTML.replace(/<[^>]*>/g, ''));
  h.see = pres => { shown = pres; played.see(pres); draw(); return text(); };
  h.reply = async games => { await h.answer(games); return text(); };
  h.writesNow = () => [...root.cells, ...root.last].map(c => c.writes);
  return Object.assign(h, { root, played, text });
}
const loaded = [OLD, OLD, OLD, `90m total · ${OLD}`, '–'];
const dated = [ENDED, OLD, ENDED, `90m total · ${ENDED}`, '–'];
const row = (id, at) => ({ game_id: id, listed: true, last_played_at: at });

test('a session seen to end hours late is dated by the server, not by when it was seen', async () => {
  for (const after of [{ status: 'online' }, { status: 'offline' }, { ...playing('a'), status: 'offline' }, playing('unlisted')]) {
    const h = playedPage({ status: 'online' });
    assert.deepEqual(h.see(playing('a')), ['Now', ...loaded.slice(1)]);
    assert.equal(h.asks.length, 0, 'starting a game asks nothing');
    assert.deepEqual(h.see(after), loaded, 'no guess while the server is asked');
    assert.match(h.asks[0], /^\/users\/bob\/profile\?show=games&sort=recent&/);
    assert.deepEqual(await h.reply([row('a', ENDED), row('b', ENDED)]), dated, JSON.stringify(after));
    const before = h.writesNow();
    h.see(after);
    assert.deepEqual(h.writesNow(), before, 'later polls write nothing');
    assert.equal(h.asks.length, 1);
  }
});

test('switching games refreshes the one left, including a game playing when the page loaded', async () => {
  const h = playedPage(playing('a'));
  h.see(playing('b'));
  assert.deepEqual(await h.reply([row('a', ENDED)]), [ENDED, 'Now', ENDED, `90m total · ${ENDED}`, '–']);
  const before = h.writesNow();
  h.see({ status: 'online' });
  assert.deepEqual(await h.reply([row('b', ENDED)]), [ENDED, ENDED, ENDED, `90m total · ${ENDED}`, ENDED]);
  assert.deepEqual(h.writesNow().map((n, i) => n - before[i]), [0, 2, 0, 0, 1], 'Now, then the loaded date, then the server one; others untouched');
});

test('a game the server leaves out, or a failed request, keeps the loaded date', async () => {
  for (const games of [[], [row('b', ENDED)], [row('unlisted', ENDED)], [row('a', null)]]) {
    const h = playedPage(playing('a'));
    h.see({ status: 'online' });
    assert.deepEqual(await h.reply(games), loaded, JSON.stringify(games));
  }
  const h = playedPage(playing('a'));
  h.see({ status: 'online' });
  h.queue.shift().no(new Error('gone'));
  await tick();
  assert.deepEqual(h.text(), loaded);
});

test('losing sight of the presence asks nothing and drops what was fetched, even a late answer', async () => {
  const gone = playedPage(playing('a'));
  assert.deepEqual(gone.see(null), loaded);
  gone.see({ status: 'online' });
  assert.equal(gone.asks.length, 0);

  const h = playedPage(playing('a'));
  h.see({ status: 'online' });
  await h.reply([row('a', ENDED)]);
  assert.deepEqual(h.see(null), loaded);
  assert.equal(h.played.at('a', OLD), OLD, 'nor does a later redraw or page show it');

  const late = playedPage(playing('a'));
  late.see({ status: 'online' });
  late.see(null);
  late.see({ status: 'online' });
  assert.deepEqual(await late.reply([row('a', ENDED)]), loaded);
});

test('an answer arriving after the profile is left is ignored', async () => {
  const h = playedPage(playing('a'));
  h.see({ status: 'online' });
  h.here = false;
  const before = h.writesNow();
  assert.deepEqual(await h.reply([row('a', ENDED)]), loaded);
  assert.deepEqual(h.writesNow(), before);
});

test('a later games page beats what was fetched, and answers out of order keep the newest', async () => {
  const h = playedPage(playing('a'));
  h.see({ status: 'online' });
  h.see(playing('a'));
  h.see({ status: 'online' });
  const [first, second] = h.queue;
  second.ok({ games: [row('a', ENDED)] });
  await tick();
  first.ok({ games: [row('a', '2027-01-01T01:00:00Z')] });
  await tick();
  assert.equal(h.played.at('a', OLD), ENDED);
  assert.equal(h.played.at('a', '2027-01-01T08:00:00Z'), '2027-01-01T08:00:00Z');
});

test('every played date on the profile goes through the refreshed dates', () => {
  assert.match(app, /lastPlayedHtml\(shownPres, g\.game_id, played\.at\(g\.game_id, g\.last_played_at\)\)/);
  assert.match(app, /rows\.map\(\(g, i\) => mpRow\(g, i, week, mx\)\)/);
  assert.ok(app.includes('<td class="n mp-last" $' + '{data}>$' + '{tableValue(at ? lastPlayed(at) : "–")}</td>'));
  assert.match(app, /\(\) => syncPlayedCells\(root, shownPres, played\)\);/);
  assert.match(app, /page = \$\("\.pbanner", root\);/);
  assert.match(app, /played\.see\(next\);\s*banner\.show\(next\);\s*syncPlayedCells\(root, next, played\);/);
});

test('redrawing the header adds no document listeners', () => {
  assert.doesNotMatch(between('function fillHeaderRight', 'async function logout'), /document\.addEventListener/);
});

test('the friends panel shows a listed game with one icon and one link', () => {
  const src = between('    const friendStatus = f => {', '    /* The server sends every friend');
  const helpers = between('/* Shared friend presence.', '/* Update changed friend rows');
  const friendStatus = vm.runInNewContext(helpers + src + '; friendStatus', {
    friendGameHtml: (id, name) => (id === 'wow' ? `<a href="/games/wow"><img><span>${name}</span></a>` : '<img>' + name),
    presenceLine: p => p.status === 'offline'
      ? { html: 'Offline', title: 'Offline', kind: 'offline' }
      : { html: '', title: 'Playing ' + p.game_name, kind: 'playing' },
    presenceHtml: line => line.html,
    isUnlisted: id => id === 'unlisted',
    icon: () => '<img>', initial: s => s[0], esc: s => s, listenOf: () => '',
  });
  assert.equal(friendStatus({ status: 'online', game_id: 'wow', game_name: 'WoW' }), '<div class="gm-st fp-text"><a href="/games/wow"><img><span>WoW</span></a></div>');
  assert.equal(friendStatus({ status: 'online', game_id: 'unlisted', game_name: 'a game' }), '<div class="gm-st fp-text"><img>a game</div>');
});

test('motion is off under reduced motion and only moves transform and opacity', () => {
  const always = motion.slice(0, motion.indexOf('@media'));
  assert.doesNotMatch(always, /animation|transition/);
  assert.equal((motion.match(/@media/g) || []).length, (motion.match(/prefers-reduced-motion:(?:no-preference|reduce)/g) || []).length);
  for (const [, body] of motion.matchAll(/@keyframes [\w-]+\{((?:[^{}]*\{[^{}]*\})*)\}/g))
    for (const [, prop] of body.matchAll(/[{;]\s*([a-z-]+):/g)) assert.match(prop, /^(transform|opacity)$/);
});
