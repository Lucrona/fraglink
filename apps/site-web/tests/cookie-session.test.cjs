// The website's sign-in is an HttpOnly cookie: no token in storage or in URLs, and an old
// stored token is swapped for the cookie before anything signed-in is asked for.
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
const USER = { id: 'u1', handle: 'jo', display_name: 'Jo' };
const reply = (status, body) => ({ ok: status < 300, status, text: async () => body ? JSON.stringify(body) : '', json: async () => body });
const settle = async () => { for (let i = 0; i < 20; i++) await null; };

// `stored`: localStorage at page load. `cookie`: whether fl_signed_in is already set.
function page({ stored = {}, cookie = false, respond } = {}) {
  const storage = new Map(Object.entries(stored)), jar = new Map(cookie ? [['fl_signed_in', '1']] : []), calls = [];
  const ctx = {
    API: '/api/v1', TK: 'fl_token', UK: 'fl_user',
    localStorage: {
      getItem: k => storage.has(k) ? storage.get(k) : null,
      setItem: (k, v) => storage.set(k, String(v)),
      removeItem: k => storage.delete(k),
    },
    document: {
      get cookie() { return [...jar].map(([k, v]) => k + '=' + v).join('; '); },
      set cookie(s) {
        const [pair, ...attrs] = s.split(';'), i = pair.indexOf('=');
        if (attrs.some(a => a.trim() === 'Max-Age=0')) jar.delete(pair.slice(0, i));
        else jar.set(pair.slice(0, i), pair.slice(i + 1));
      },
    },
    location: { protocol: 'https:', host: 'playfraglink.com' },
    fetch: async (url, opt = {}) => { calls.push({ url, opt }); return respond(url, opt, jar); },
  };
  vm.createContext(ctx);
  vm.runInContext([
    between('/* session:start */', '/* session:end */'),
    between('const EARLY = new Map();', '/* ---------- formatting ---------- */'),
    app.match(/^function friendsWsUrl\(\) \{[\s\S]*?\n\}/m)[0],
    'this.out = { token, me, setSession, clearSession, sessionReady, api, friendsWsUrl };',
  ].join('\n'), ctx);
  return { ...ctx.out, storage, jar, calls };
}

const server = (status = 204) => (url, opt, jar) => {
  if (url === '/api/v1/auth/cookie-session') {
    if (status === 204) jar.set('fl_signed_in', '1');
    return reply(status);
  }
  if (url === '/api/v1/me') return reply(200, { user: USER });
  return reply(200, {});
};

test('a stored token is swapped for the cookie, then forgotten', async () => {
  const p = page({ stored: { fl_token: 'old', fl_user: JSON.stringify(USER) }, respond: server() });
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
  let done;
  const p = page({
    stored: { fl_token: 'old', fl_user: JSON.stringify(USER) },
    respond: (url, opt, jar) => url.endsWith('/cookie-session')
      ? new Promise(ok => { done = () => { jar.set('fl_signed_in', '1'); ok(reply(204)); }; })
      : reply(200, {}),
  });
  const asked = p.api('/friends');
  await settle();
  assert.equal(p.calls.length, 1);
  done();
  await asked;
  assert.equal(p.calls[1].url, '/api/v1/friends');
});

test('a dead stored token is dropped; an unanswered one is kept for next time', async () => {
  const dead = page({ stored: { fl_token: 'old', fl_user: JSON.stringify(USER) }, respond: server(401) });
  await dead.sessionReady;
  assert.deepEqual([...dead.storage.keys()], []);
  assert.equal(dead.token(), null);

  for (const respond of [server(500), server(404), () => { throw new Error('offline'); }]) {
    const p = page({ stored: { fl_token: 'old' }, respond });
    await p.sessionReady;
    assert.equal(p.storage.get('fl_token'), 'old');
    assert.equal(p.token(), null);
  }
});

test('signed in by cookie: the profile is fetched once and no token is stored', async () => {
  const p = page({ cookie: true, respond: server() });
  await p.sessionReady;
  assert.equal(p.token(), 'u1');
  assert.equal(p.me().handle, 'jo');
  p.setSession(USER);
  assert.deepEqual([...p.storage.keys()], ['fl_user']);
});

test('API calls send the cookie, and the CSRF header on writes only', async () => {
  const p = page({ cookie: true, stored: { fl_user: JSON.stringify(USER) }, respond: server() });
  await p.api('/friends');
  await p.api('/me/privacy', { method: 'POST', body: {} });
  await p.api('/devices/1', { method: 'DELETE' });
  assert.deepEqual(p.calls.map(c => c.opt.headers['X-Fraglink-CSRF']), [undefined, '1', '1']);
  for (const c of p.calls) {
    assert.equal(c.opt.credentials, 'same-origin');
    assert.equal(c.opt.headers.Authorization, undefined);
  }
});

test('a dead session clears the hint cookie and the cached profile', async () => {
  const p = page({ cookie: true, stored: { fl_user: JSON.stringify(USER) }, respond: () => reply(401, { error: 'unauthorized' }) });
  await assert.rejects(p.api('/friends'));
  assert.equal(p.token(), null);
  assert.equal(p.jar.size, 0);
  assert.equal(p.storage.size, 0);
});

test('no token in the WebSocket URL, storage or upload requests', () => {
  const p = page({ cookie: true, stored: { fl_user: JSON.stringify(USER) }, respond: server() });
  assert.equal(p.friendsWsUrl(), 'wss://playfraglink.com/api/v1/ws');
  assert.doesNotMatch(app, /\?token="|setItem\(TK/);
  // the one bearer header left in app.js is the swap itself
  assert.equal(app.match(/Bearer /g).length, 1);
  // HQ loads admin.js with its own window.FL, which keeps its bearer header there
  assert.equal(admin.match(/Bearer /g).length, 1);
  assert.match(admin, /window\.FL\.cookieAuth \? \{ "X-Fraglink-CSRF": "1" \} : \{ Authorization: "Bearer " \+ token\(\) \}/);
  assert.match(app, /window\.FL = \{[^}]*\bcookieAuth: true\b/);
});
