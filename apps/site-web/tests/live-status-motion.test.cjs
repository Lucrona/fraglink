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
function harness(relation) {
  const h = { now: 0, calls: [], queue: [], listeners: {}, timer: null, visibility: 'visible', token: 't' };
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
    setTimeout: fn => { h.timer = fn; return 1; }, clearTimeout: () => { h.timer = null; },
    api: p => { h.calls.push(p); return new Promise((ok, no) => h.queue.push({ ok, no })); },
    loadIcons: async () => {}, syncPulse: () => {},
    renderHeader: () => {},
    presenceLine: p => ({ html: p.game_name || p.status, title: '', kind: 'x' }),
    presenceMark: () => '', presenceHtml: l => l.html,
  });
  // the real listener registry
  vm.runInContext(between('const LIVE_FRIENDS', 'function applyFriendsSnapshot'), ctx);
  vm.runInContext(between("/* The profile header's status line. */", 'function genreParts'), ctx);
  ctx.watchProfileStatus({}, { handle: 'bob', relation, presence: { status: 'online' } });
  h.el = el;
  h.wait = async ms => { h.now += ms; const fn = h.timer; h.timer = null; if (fn) fn(); await tick(); };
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

test('the friends panel shows a listed game with one icon and one link', () => {
  const src = between('    const friendStatus = f => {', '    /* The server sends every friend');
  const friendStatus = vm.runInNewContext(`${src}; friendStatus`, {
    friendGameHtml: (id, name) => (id === 'wow' ? `<a href="/games/wow"><img><span>${name}</span></a>` : name),
    icon: () => '<img>', initial: s => s[0], esc: s => s, listenOf: () => '',
  });
  assert.equal(friendStatus({ game_id: 'wow', game_name: 'WoW' }), '<div class="gm-st"><a href="/games/wow"><img><span>WoW</span></a></div>');
  assert.equal(friendStatus({ game_id: 'unlisted', game_name: 'a game' }), '<div class="gm-st"><img>a game</div>');
});

test('motion is off under reduced motion and only moves transform and opacity', () => {
  const always = motion.slice(0, motion.indexOf('@media'));
  assert.doesNotMatch(always, /animation|transition/);
  assert.equal((motion.match(/@media/g) || []).length, (motion.match(/prefers-reduced-motion:no-preference/g) || []).length);
  for (const [, body] of motion.matchAll(/@keyframes [\w-]+\{((?:[^{}]*\{[^{}]*\})*)\}/g))
    for (const [, prop] of body.matchAll(/[{;]\s*([a-z-]+):/g)) assert.match(prop, /^(transform|opacity)$/);
});
