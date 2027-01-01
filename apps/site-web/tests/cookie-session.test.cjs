// The website's sign-in is an HttpOnly cookie: no token in storage or in URLs, and an old
// stored token is swapped for the cookie before anything signed-in is asked for. Account details
// stay in the page's memory: nothing about the account is kept in the browser's storage.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = name => fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', name), 'utf8');
const app = read('app.js');
const admin = read('admin.js');
const between = (a, b) => {
  const i = app.indexOf(a), j = app.indexOf(b, i);
  assert.ok(i >= 0 && j > i, a);
  return app.slice(i, j);
};
const USER = { id: 'u1', handle: 'jo', display_name: 'Jo', email: 'jo@example.com', staff_role: 'admin', timezone: 'Pacific/Auckland', email_verified: false, mail_live: true };
const OTHER = { id: 'u2', handle: 'sam', display_name: 'Sam', email: 'sam@example.com' };
const OLD = { fl_user: JSON.stringify(USER), 'fl_ob_hide:jo': '1', fl_dob_block_until: '1' };
const reply = (status, body) => ({ ok: status < 300, status, text: async () => body ? JSON.stringify(body) : '', json: async () => body });
const settle = async () => { for (let i = 0; i < 40; i++) await null; };
const later = () => { let resolve; const promise = new Promise(r => { resolve = r; }); return { promise, resolve }; };

// One browser: storage, cookies and BroadcastChannel shared by every page (tab) opened in it.
function browser({ stored = {}, cookie = false, blocked = false } = {}) {
  const storage = new Map(Object.entries(stored)), jar = new Map(cookie ? [['fl_signed_in', '1']] : []), channels = [];
  const guard = () => { if (blocked) throw new Error('SecurityError'); };
  // one view per tab: a real change is told to every other tab, as the `storage` event does
  const tabs = [];
  const view = on => {
    const changed = (key, newValue) => { for (const t of tabs) if (t !== on && t.storage) t.storage({ key, newValue }); };
    return {
      get length() { guard(); return storage.size; },
      key: i => { guard(); return [...storage.keys()][i]; },
      getItem: k => { guard(); return storage.has(k) ? storage.get(k) : null; },
      setItem: (k, v) => { guard(); if (storage.get(k) === String(v)) return; storage.set(k, String(v)); changed(k, String(v)); },
      removeItem: k => { guard(); if (storage.delete(k)) changed(k, null); },
    };
  };
  return { storage, jar, channels, tabs, view };
}
// A tab still running the previous website: it only has the shared storage and cookie.
const oldTab = b => {
  const ls = b.view({});
  return {
    signIn: u => { b.jar.set('fl_signed_in', '1'); ls.setItem('fl_user', JSON.stringify(u)); },
    write: (k, v) => ls.setItem(k, v),
    signOut: () => { ls.removeItem('fl_user'); b.jar.delete('fl_signed_in'); },
  };
};

// A page load. `respond(url, opt, jar)` is the server.
function page({ respond = server(), in: b, source = [], globals = {}, expose = [], ...setup } = {}) {
  b = b || browser(setup);
  const calls = [], on = {}, docOn = {}, state = { reloads: 0 }, timers = [];
  b.tabs.push(on);
  class BroadcastChannel {
    constructor(name) { this.name = name; b.channels.push(this); }
    postMessage(data) { for (const c of b.channels) if (c !== this && c.name === this.name && c.onmessage) c.onmessage({ data }); }
  }
  const document = {
    visibilityState: 'visible',
    documentElement: { style: {} },
    addEventListener: (n, f) => { docOn[n] = f; },
    get cookie() { return [...b.jar].map(([k, v]) => k + '=' + v).join('; '); },
    set cookie(s) {
      const [pair, ...attrs] = s.split(';'), i = pair.indexOf('=');
      if (attrs.some(a => a.trim() === 'Max-Age=0')) b.jar.delete(pair.slice(0, i));
      else b.jar.set(pair.slice(0, i), pair.slice(i + 1));
    },
  };
  const ctx = {
    API: '/api/v1', TK: 'fl_token', UK: 'fl_user', OB_HIDE: 'fl_ob_hide', localStorage: b.view(on), BroadcastChannel, document,
    setInterval: f => { timers.push(f); },
    addEventListener: (n, f) => { on[n] = f; },
    location: { protocol: 'https:', host: 'playfraglink.com', reload: () => { state.reloads++; } },
    fetch: async (url, opt = {}) => { calls.push({ url, opt }); return respond(url, opt, b.jar); },
    ...globals,
  };
  vm.createContext(ctx);
  vm.runInContext([
    between('/* session:start */', '/* session:end */'),
    between('const EARLY = new Map();', '/* ---------- formatting ---------- */'),
    app.match(/^function friendsWsUrl\(\) \{[\s\S]*?\n\}/m)[0],
    // a first data request, as startEarly makes it
    'this.startHome = () => { const p = api("/home"); p.catch(() => {}); EARLY.set("/home", p); };',
    ...source,
    `this.out = { token, me, setSession, clearSession, sessionReady, api, friendsWsUrl${expose.map(n => ', ' + n).join('')} };`,
  ].join('\n'), ctx);
  return { ...ctx.out, ctx, browser: b, storage: b.storage, jar: b.jar, calls, on, docOn, state, document, timers };
}

const server = (status = 204, user = () => USER) => (url, opt, jar) => {
  if (url === '/api/v1/auth/cookie-session') {
    if (status === 204) jar.set('fl_signed_in', '1');
    return reply(status);
  }
  if (url === '/api/v1/me') return reply(200, { user: user() });
  return reply(200, {});
};
const dead = () => reply(401, { error: 'unauthorized' });
const urls = p => p.calls.map(c => c.url.replace('/api/v1', ''));

/* ---------- sign-in cookie ---------- */
test('a stored token is swapped for the cookie, then forgotten', async () => {
  const p = page({ stored: { fl_token: 'old', ...OLD } });
  await p.sessionReady;
  const [first] = p.calls;
  assert.equal(first.url, '/api/v1/auth/cookie-session');
  assert.equal(first.opt.method, 'POST');
  assert.equal(first.opt.credentials, 'same-origin');
  assert.equal(first.opt.headers.Authorization, 'Bearer old');
  assert.equal(first.opt.headers['X-Fraglink-CSRF'], '1');
  assert.equal(p.storage.has('fl_token'), false);
  assert.equal(p.token(), 'u1');
});

test('signed-in calls wait for the swap', async () => {
  const wait = later();
  const p = page({
    stored: { fl_token: 'old' },
    respond: async (url, opt, jar) => {
      if (url.endsWith('/cookie-session')) { await wait.promise; jar.set('fl_signed_in', '1'); return reply(204); }
      return reply(200, { user: USER });
    },
  });
  const asked = p.api('/friends');
  await settle();
  assert.equal(p.calls.length, 1);
  wait.resolve();
  await asked;
  assert.ok(urls(p).indexOf('/friends') > 0);
});

test('a dead stored token is dropped; an unanswered one is kept for next time', async () => {
  const gone = page({ stored: { fl_token: 'old', ...OLD }, respond: server(401) });
  await gone.sessionReady;
  assert.deepEqual([...gone.storage.keys()].sort(), ['fl_dob_block_until', 'fl_ob_hide']);
  assert.equal(gone.token(), null);

  for (const respond of [server(500), server(404), () => { throw new Error('offline'); }]) {
    const p = page({ stored: { fl_token: 'old' }, respond });
    await p.sessionReady;
    assert.equal(p.storage.get('fl_token'), 'old');
    assert.equal(p.token(), null);
  }
});

test('API calls send the cookie, and the CSRF header on writes only', async () => {
  const p = page({ cookie: true });
  await p.sessionReady;
  await p.api('/friends');
  await p.api('/me/privacy', { method: 'POST', body: {} });
  await p.api('/devices/1', { method: 'DELETE' });
  assert.deepEqual(p.calls.slice(1).map(c => c.opt.headers['X-Fraglink-CSRF']), [undefined, '1', '1']);
  for (const c of p.calls) {
    assert.equal(c.opt.credentials, 'same-origin');
    assert.equal((c.opt.headers || {}).Authorization, undefined);
  }
});

test('no token in the WebSocket URL, storage or upload requests', () => {
  const p = page({ cookie: true });
  assert.equal(p.friendsWsUrl(), 'wss://playfraglink.com/api/v1/ws');
  assert.doesNotMatch(app, /\?token="|setItem\(TK/);
  // the one bearer header left in app.js is the swap itself
  assert.equal(app.match(/Bearer /g).length, 1);
  // HQ loads admin.js with its own window.FL, which keeps its bearer header there
  assert.equal(admin.match(/Bearer /g).length, 1);
  assert.match(admin, /window\.FL\.cookieAuth \? \{ "X-Fraglink-CSRF": "1" \} : \{ Authorization: "Bearer " \+ token\(\) \}/);
  assert.match(app, /window\.FL = \{[^}]*\bcookieAuth: true\b/);
});

/* ---------- nothing about the account in storage ---------- */
test('an old account cache is removed at once: signed in, signed out or offline', () => {
  for (const cookie of [true, false]) {
    const p = page({ cookie, stored: OLD, respond: () => { throw new Error('offline'); } });
    // before anything is awaited
    assert.deepEqual([...p.storage.keys()].sort(), ['fl_dob_block_until', 'fl_ob_hide']);
    assert.equal(p.storage.get('fl_ob_hide'), '1');
    assert.equal(p.me(), null);
  }
});

test('the only things the site writes to localStorage carry no account data', () => {
  const writes = [...new Set([...app.matchAll(/localStorage\.setItem\(([^,]+),/g)].map(m => m[1]))].sort();
  assert.deepEqual(writes, ['"fl_dob_block_until"', 'OB_HIDE']);
  assert.match(app, /OB_HIDE = "fl_ob_hide"[,;]/);
  assert.doesNotMatch(admin, /localStorage/);
  assert.doesNotMatch(app, /indexedDB|sessionStorage\.setItem\(UK/);
});

test('signing in and signing up keep no account data in the browser', async () => {
  for (const kind of ['login', 'signup']) {
    const el = () => {
      const on = {};
      return { on, addEventListener: (n, f) => { on[n] = f; }, insertAdjacentHTML() {}, focus() {} };
    };
    const field = value => ({ ...el(), value });
    const form = Object.assign(el(), {
      login: field('jo@example.com'), email: field('jo@example.com'), handle: field('jo'),
      password: field('pw'), password2: field('pw'), dob_year: field('1990'), dob_month: field('01'), dob_day: field('01'),
    });
    const p = page({
      respond: (url, opt, jar) => { if (url.includes('/auth/')) { jar.set('fl_signed_in', '1'); return reply(200, { user: USER }); } return reply(200, {}); },
      source: ['const pages = {};', between('pages.login = () => {', 'pages.forgot = () => {')],
      globals: {
        $: s => s === '#' + kind ? form : el(), qs: () => null, safeNext: () => null, showOk() {}, formErr(e, x) { throw x; },
        loadTurnstile() {}, turnstileToken: () => null, turnstileReset() {},
      },
      expose: ['pages'],
    });
    await p.sessionReady;
    p.pages[kind]();
    await form.on.submit({ preventDefault() {} });
    assert.equal(p.me().email, USER.email, kind);
    assert.deepEqual([...p.storage], [], kind);
    assert.deepEqual([...p.jar.keys()], ['fl_signed_in'], kind);
  }
});

test('the email comes from the API, asked once, and shows in the confirm banner', async () => {
  let bar;
  const p = page({
    cookie: true,
    source: [app.match(/^function verifyBar\(\) \{[\s\S]*?\n\}/m)[0]],
    globals: { $: () => null, sessionStorage: { getItem: () => null }, esc: s => s, addTopBar: d => { bar = d; } },
    expose: ['verifyBar'],
  });
  p.document.createElement = () => ({ addEventListener() {} });
  await p.sessionReady;
  p.verifyBar();
  assert.match(bar.innerHTML, /jo@example\.com/);
  // settings and home read /me as they load: they get the answer just fetched
  assert.equal((await p.api('/me')).user.email, USER.email);
  assert.deepEqual(urls(p), ['/me']);
  // later reads ask again
  await p.api('/me');
  assert.equal(p.calls.length, 2);
  assert.deepEqual([...p.storage], []);
});

test('public requests do not wait for the account', async () => {
  const wait = later();
  const p = page({ cookie: true, respond: async url => { if (url.endsWith('/me')) await wait.promise; return reply(200, { user: USER }); } });
  await p.api('/home');
  assert.deepEqual(urls(p).sort(), ['/home', '/me']);
  wait.resolve();
});

test('signed out: no account request, no reload, even when another tab signs out', async () => {
  const b = browser();
  const p = page({ in: b });
  await p.sessionReady;
  assert.equal(p.token(), null);
  assert.deepEqual(p.calls, []);
  page({ in: b }).clearSession();
  await p.on.pageshow({ persisted: true });
  p.docOn.visibilitychange();
  assert.equal(p.state.reloads, 0);
});

test('blocked storage does not stop the site', async () => {
  const p = page({ blocked: true });
  await p.sessionReady;
  await p.api('/home');
  p.clearSession();
});

/* ---------- sign-out, dead sessions, other tabs ---------- */
test('signing out drops the account and reloads the other tabs', async () => {
  const b = browser({ cookie: true });
  const a = page({ in: b }), other = page({ in: b });
  await Promise.all([a.sessionReady, other.sessionReady]);
  a.clearSession();
  assert.equal(a.me(), null);
  assert.equal(a.token(), null);
  assert.equal(a.state.reloads, 0); // it goes somewhere else by itself
  assert.equal(other.me(), null);
  assert.ok(other.state.reloads);
  assert.equal(other.document.documentElement.style.visibility, 'hidden');
});

test('a dead or paused session clears the cookie and the account, and reloads', async () => {
  let alive = true;
  const p = page({ cookie: true, respond: url => url.endsWith('/me') || alive ? reply(200, { user: USER }) : dead() });
  await p.sessionReady;
  alive = false;
  await assert.rejects(p.api('/friends'));
  assert.equal(p.me(), null);
  assert.equal(p.token(), null);
  assert.equal(p.jar.size, 0);
  assert.ok(p.state.reloads);
  // both account_paused answers in the settings page sign out
  assert.equal((app.match(/x\.code === "account_paused"\) \{ clearSession\(\)/g) || []).length, 2);
});

test('a session found dead as the page loads signs out quietly and tells the other tabs', async () => {
  const b = browser({ cookie: true });
  const held = page({ in: b });
  await held.sessionReady;
  const p = page({ in: b, respond: url => url.endsWith('/me') ? dead() : reply(200, { games: 1 }) });
  const early = p.api('/home');
  await p.sessionReady;
  assert.equal((await early).games, 1); // the public answer still counts
  assert.equal(p.token(), null);
  assert.equal(p.state.reloads, 0);
  assert.ok(held.state.reloads);
});

test('another account signing in reloads tabs showing the previous one, not the same one', async () => {
  const b = browser({ cookie: true });
  const a = page({ in: b });
  await a.sessionReady;
  const same = page({ in: b });
  await same.sessionReady;
  assert.equal(a.state.reloads, 0);
  assert.equal(same.state.reloads, 0);
  const switched = page({ in: b, respond: server(204, () => OTHER) });
  await switched.sessionReady;
  assert.ok(a.state.reloads);
  assert.ok(same.state.reloads);
  assert.equal(a.me(), null);
  assert.equal(switched.state.reloads, 0);
});

test('a switch heard while still loading: the old account answer is not shown', async () => {
  const b = browser({ cookie: true }), wait = later();
  const slow = page({ in: b, respond: async () => { await wait.promise; return reply(200, { user: USER }); } });
  await settle();
  await page({ in: b, respond: server(204, () => OTHER) }).sessionReady;
  wait.resolve();
  await slow.sessionReady;
  assert.equal(slow.me(), null);
  assert.ok(slow.state.reloads);
});

test('an old session answering late does not sign out a newer sign-in', async () => {
  const b = browser({ cookie: true }), wait = later();
  const slow = page({ in: b, respond: async () => { await wait.promise; return dead(); } });
  await settle();
  const fresh = page({ in: b, respond: server(204, () => OTHER) });
  await fresh.sessionReady;
  wait.resolve();
  await slow.sessionReady;
  assert.equal(b.jar.get('fl_signed_in'), '1');
  assert.equal(fresh.state.reloads, 0);
});

test('answers that arrive after signing out are thrown away', async () => {
  // the account itself
  const first = later();
  const a = page({ cookie: true, respond: async () => { await first.promise; return reply(200, { user: USER }); } });
  await settle();
  a.clearSession();
  first.resolve();
  await a.sessionReady;
  assert.equal(a.me(), null);
  // private data, with the sign-out done by another tab
  const second = later(), b = browser({ cookie: true });
  const p = page({ in: b, respond: async url => { if (url.endsWith('/friends')) await second.promise; return reply(200, { user: USER }); } });
  await p.sessionReady;
  const asked = assert.rejects(p.api('/friends'), e => e.status === 401);
  await settle();
  page({ in: b }).clearSession();
  second.resolve();
  await asked;
  // and nothing more is asked for by the page on its way out
  const n = p.calls.length;
  await assert.rejects(p.api('/friends'));
  assert.equal(p.calls.length, n);
});

test('coming back to a tab after the sign-in cookie has gone reloads it', async () => {
  const p = page({ cookie: true });
  await p.sessionReady;
  p.docOn.visibilitychange();
  assert.equal(p.state.reloads, 0);
  p.jar.clear();
  p.docOn.visibilitychange();
  assert.ok(p.state.reloads);
});

test('a page restored from the back/forward cache is checked before it shows again', async () => {
  let user = USER;
  const p = page({ cookie: true, respond: server(204, () => user) });
  await p.sessionReady;
  const style = p.document.documentElement.style;
  const same = p.on.pageshow({ persisted: true });
  assert.equal(style.visibility, 'hidden');
  await same;
  assert.equal(style.visibility, '');
  assert.equal(p.state.reloads, 0);
  user = OTHER;
  await p.on.pageshow({ persisted: true });
  assert.equal(style.visibility, 'hidden');
  assert.ok(p.state.reloads);
  // signed out on this very page, then "Back": reload again, never a stale or blank page
  const out = page({ cookie: true });
  await out.sessionReady;
  out.clearSession();
  await out.on.pageshow({ persisted: true });
  const n = out.state.reloads;
  assert.ok(n);
  await out.on.pageshow({ persisted: true });
  assert.ok(out.state.reloads > n);
});

/* ---------- rollout: tabs still running the previous website ---------- */
test('only a dismissal is carried over from the old per-account onboarding keys', () => {
  const p = page({ stored: { 'fl_ob_hide:jo': '0', 'fl_ob_hide:sam': '' } });
  assert.deepEqual([...p.storage], []);
});

test('what an old tab writes back is removed at once, keeping the dismissal', async () => {
  const b = browser({ cookie: true });
  const p = page({ in: b });
  await p.sessionReady;
  const old = oldTab(b);
  old.signIn(USER);
  old.write('fl_ob_hide:jo', '1');
  await settle();
  assert.deepEqual([...p.storage], [['fl_ob_hide', '1']]);
  assert.equal(p.state.reloads, 0);
  assert.deepEqual(urls(p), ['/me']); // same account: nothing to check
});

test('a new tab tidying an old entry away does not reload or query the others', async () => {
  const b = browser({ cookie: true });
  const a = page({ in: b });
  await a.sessionReady;
  b.storage.set('fl_user', JSON.stringify(USER));
  const fresh = page({ in: b });
  await fresh.sessionReady;
  await settle();
  assert.equal(a.state.reloads + fresh.state.reloads, 0);
  assert.deepEqual(urls(a), ['/me']);
});

test('an old tab switching account reloads this one; a stale write from it does not', async () => {
  let user = USER;
  const b = browser({ cookie: true });
  const a = page({ in: b, respond: server(204, () => user) });
  const c = page({ in: b, respond: server(204, () => user) });
  await Promise.all([a.sessionReady, c.sessionReady]);
  oldTab(b).write('fl_user', JSON.stringify(OTHER)); // the cookie is still this account's
  await settle();
  assert.equal(a.state.reloads + c.state.reloads, 0);
  user = OTHER;
  oldTab(b).signIn(OTHER);
  await settle();
  assert.equal(a.state.reloads, 1);
  assert.equal(c.state.reloads, 1);
  assert.equal(a.me(), null);
  assert.equal(b.storage.size, 0);
});

test('an old tab switching account while this one is loading', async () => {
  const b = browser({ cookie: true }), wait = later();
  let n = 0;
  const p = page({ in: b, respond: async () => { if (n++) return reply(200, { user: OTHER }); await wait.promise; return reply(200, { user: USER }); } });
  await settle();
  oldTab(b).signIn(OTHER);
  wait.resolve();
  await settle();
  assert.equal(p.state.reloads, 1);
  assert.equal(p.me(), null);
});

test('an old tab signing out reloads this one on return, though its entry was already removed', async () => {
  const b = browser({ cookie: true });
  const old = oldTab(b);
  const p = page({ in: b });
  await p.sessionReady;
  old.signIn(USER);
  await settle();
  assert.equal(p.state.reloads, 0);
  old.signOut(); // nothing left to remove, so no storage event
  p.docOn.visibilitychange();
  assert.equal(p.state.reloads, 1);
  assert.equal(p.me(), null);
});

test('a removal heard after the cookie has gone reloads at once', async () => {
  const p = page({ cookie: true });
  await p.sessionReady;
  p.jar.clear();
  p.on.storage({ key: 'fl_user', newValue: null });
  assert.equal(p.state.reloads, 1);
});

test('signed out: old entries are removed without asking the API or reloading', async () => {
  const b = browser();
  const p = page({ in: b });
  await p.sessionReady;
  oldTab(b).write('fl_user', JSON.stringify(USER));
  await settle();
  assert.deepEqual([...b.storage], []);
  assert.deepEqual(p.calls, []);
  assert.equal(p.state.reloads, 0);
});

/* ---------- the first /me answer ---------- */
test('a write drops the first /me answer, so a later read is not stale', async () => {
  for (const method of ['POST', 'PUT', 'PATCH', 'DELETE']) {
    const p = page({ cookie: true });
    await p.sessionReady;
    await p.api('/me/profile', { method });
    await p.api('/me');
    assert.deepEqual(urls(p), ['/me', '/me/profile', '/me'], method);
  }
});

test('a write sent while the first /me is on its way drops that answer too', async () => {
  const wait = later();
  let n = 0;
  const p = page({ cookie: true, respond: async url => { if (url.endsWith('/me') && !n++) await wait.promise; return reply(200, { user: USER }); } });
  await settle();
  await p.api('/me/profile', { method: 'POST', body: {} });
  wait.resolve();
  await p.sessionReady;
  await p.api('/me');
  assert.deepEqual(urls(p), ['/me', '/me/profile', '/me']);
});

/* ---------- saved time zone ---------- */
test('the saved time zone applies when the account arrives, without reloading', async () => {
  const p = page({
    cookie: true,
    globals: { TZ: 'UTC', Intl, Date },
    source: [between('const okZone', '/** Neutral two-button'), between('const sepMonth', '/* Friends\' activity rows'),
      'const day = at => fullDate.format(new Date(at));'],
    expose: ['day'],
  });
  const at = '2026-12-24T20:00:00Z'; // already the 25th in Auckland
  assert.equal(p.day(at), '24 Dec 2026');
  await p.sessionReady;
  assert.equal(p.day(at), '25 Dec 2026');
  assert.equal(p.state.reloads, 0);
  assert.doesNotMatch(app, /SAVED0\) [^\n]*location\.reload/);
});

test('nothing polls the cookie: a visible tab leaves a deletion or sign-out in progress alone', async () => {
  const p = page({ cookie: true });
  await p.sessionReady;
  // the server has just cleared the cookie, and this page is about to show its own notice
  p.jar.clear();
  assert.equal(p.timers.length, 0);
  assert.equal(p.state.reloads, 0);
});

/* ---------- another tab signs in before this one has its account ---------- */
// The first /me fails, and the first answer to `path` (the old session's) is held back.
async function crossed(path, ask, { late = dead(), signIn } = {}) {
  const b = browser({ cookie: true }), wait = later();
  let n = 0, mine = 0;
  const slow = page({ in: b, respond: async url => {
    if (url === '/api/v1/me') return mine++ ? reply(200, { user: OTHER }) : reply(500);
    if (url !== '/api/v1' + path || n++) return reply(200, { fresh: true });
    await wait.promise;
    return late;
  } });
  await slow.sessionReady;
  const asked = ask(slow);
  asked.catch(() => {});
  await settle();
  let fresh = { state: { reloads: 0 } };
  if (signIn) signIn(b);
  else {
    fresh = page({ in: b, respond: server(204, () => OTHER) });
    await fresh.sessionReady;
  }
  wait.resolve();
  return { b, slow, fresh, asked };
}
const asks = (p, path) => p.calls.filter(c => c.url === '/api/v1' + path).length;

test('a late 401 from the previous session does not sign out a sign-in made in another tab', async () => {
  const { b, slow, fresh, asked } = await crossed('/friends', p => p.api('/friends'));
  assert.equal((await asked).fresh, true); // asked again, with the cookie there is now
  assert.equal(b.jar.get('fl_signed_in'), '1');
  assert.equal(fresh.state.reloads, 0);
  assert.equal(asks(slow, '/friends'), 2);
});

test('a late answer with the previous account data is asked for again, not used', async () => {
  const { asked } = await crossed('/friends', p => p.api('/friends'), { late: reply(200, { fresh: false }) });
  assert.equal((await asked).fresh, true);
});

test('asking again works for a first data request started before the page was ready', async () => {
  const { asked } = await crossed('/home', p => { p.ctx.startHome(); return p.api('/home'); });
  assert.equal((await asked).fresh, true);
});

test('a late 401 to a write is reported, signs nothing out and is not sent twice', async () => {
  const { b, slow, fresh, asked } = await crossed('/me/privacy', p => p.api('/me/privacy', { method: 'POST', body: {} }));
  await assert.rejects(asked, e => e.status === 401);
  assert.equal(b.jar.get('fl_signed_in'), '1');
  assert.equal(fresh.state.reloads + slow.state.reloads, 0);
  assert.equal(asks(slow, '/me/privacy'), 1);
});

test('an old tab signing in while this one has no account yet: same protection', async () => {
  const { b, asked } = await crossed('/friends', p => p.api('/friends'), { signIn: x => oldTab(x).signIn(OTHER) });
  await asked.catch(() => {});
  assert.equal(b.jar.get('fl_signed_in'), '1');
});

test('a dead session still signs out when the only sign-in heard came before the request', async () => {
  const b = browser({ cookie: true });
  const p = page({ in: b, respond: url => url.endsWith('/me') ? reply(500) : dead() });
  await p.sessionReady;
  await page({ in: b }).sessionReady;
  await assert.rejects(p.api('/friends'), e => e.status === 401);
  assert.equal(b.jar.size, 0);
  assert.ok(p.state.reloads);
});

/* ---------- the page is drawn from the account ---------- */
test('when only the second /me answers, the page is drawn signed in, once, without reloading', async () => {
  for (const first of [500, 200]) {
    let n = 0;
    const drawn = [], live = [];
    const p = page({
      cookie: true,
      respond: url => url.endsWith('/me') && !n++ && first === 500 ? reply(500) : reply(200, { user: USER }),
      source: [
        'const pages = { home: () => { drawn.push((token() && me() || {}).id || null); } };',
        between('/* ---------- boot ---------- */', '// WoW character popup'),
      ],
      globals: {
        drawn, featuresReady: Promise.resolve(), renderHeader() {}, applyFeatures: () => true, banner() {}, verifyBar() {},
        $$: () => [], qs: () => null, startFriendsLive: () => live.push(1), onFriendsLive() {},
      },
    });
    p.document.body = { dataset: { page: 'home' } };
    await p.docOn.DOMContentLoaded();
    await settle();
    assert.deepEqual(drawn, ['u1'], String(first));
    assert.equal(live.length, 1);
    assert.equal(p.state.reloads, 0);
    assert.equal(p.calls.length, first === 500 ? 2 : 1);
  }
});
