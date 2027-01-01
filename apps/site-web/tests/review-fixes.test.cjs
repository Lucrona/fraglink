const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const root = path.join(__dirname, '..');
const read = f => fs.readFileSync(path.join(root, f), 'utf8');
const app = read('static/assets/app.js');
const site = read('static/assets/site.css');
const optd = read('static/assets/option-d.css');
const home = read('pages/index.html');

const between = (from, to) => {
  const a = app.indexOf(from), b = app.indexOf(to, a);
  assert.ok(a >= 0 && b > a, `missing ${from} .. ${to}`);
  return app.slice(a, b);
};
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const nf = new Intl.NumberFormat('en');

/* Renders pages.game against a canned API answer and returns the markup. */
async function renderGame(d, { signedIn = false, clipped = false } = {}) {
  const more = { hidden: true, isConnected: true, addEventListener() {}, remove() {} };
  const about = { scrollHeight: clipped ? 200 : 80, clientHeight: 80, classList: { contains: () => false, add() {} } };
  const el = {
    innerHTML: '',
    getAttribute: () => '2', setAttribute() {},
    querySelector: s => s === '[data-gp-more]' && el.innerHTML.includes('data-gp-more') ? more
      : s === '.gp-about' ? about : null,
  };
  const listeners = {};
  const ctx = {
    pages: {}, esc, nf, encodeURIComponent, decodeURIComponent,
    location: { pathname: '/games/x' },
    document: { querySelector: () => el, title: '' },
    window: { flCrumb() {} },
    api: async () => d,
    initial: s => s[0],
    token: () => signedIn ? 't' : null,
    me: () => signedIn ? { handle: 'a' } : null,
    fullDate: new Intl.DateTimeFormat('en-AU'),
    addEventListener: (n, f) => { listeners[n] = f; },
    removeEventListener() {},
  };
  vm.createContext(ctx);
  vm.runInContext(app.match(/^function hrsShort.*$/m)[0] + '\n' + between('let gpResize', 'pages.login = '), ctx);
  await ctx.pages.game();
  return { html: el.innerHTML, more, about, resize: listeners.resize };
}
const game = extra => ({ game_id: 'cs2', name: 'CS', news: [], info: {}, stats_visible: false, stats: null, min_players: 1, ...extra });
const stats = s => game({ stats_visible: true, stats: { players_this_week: 1, sessions: 2, ...s } });

test('1: imported hours are labelled, with tracked time alongside', async () => {
  const { html } = await renderGame(stats({ total_minutes: 6000, tracked_minutes: 5, has_imported: true, sessions: 1 }));
  assert.match(html, /<b>100 h<\/b><span>Community total<\/span><small class="gp-sup">Includes imported · 5 min tracked on Fraglink</);
  assert.match(html, /<span>Tracked session<\/span>/);
  const none = await renderGame(stats({ total_minutes: 600, tracked_minutes: 0, has_imported: true }));
  assert.match(none.html, /<small class="gp-sup">Includes imported<\/small>/);
});

test('1: tracked-only games have no imported line and show minutes under an hour', async () => {
  const { html } = await renderGame(stats({ total_minutes: 5, tracked_minutes: 5, has_imported: false }));
  assert.match(html, /<b>5 min<\/b><span>Community total<\/span>/);
  assert.match(html, /<span>Tracked sessions<\/span>/);
  assert.doesNotMatch(html, /Includes imported|0\.1 h/);
});

test('2: every homepage game count updates, and release dates do not slip a day', () => {
  assert.match(home, /class="lead">Track your playtime across <span data-game-count>10,000\+<\/span> PC games/);
  assert.equal(home.replace(/<[^>]*data-game-count[^>]*>10,000\+<\//g, '').includes('10,000+'), false);
  const src = between('const sepMonth', '/* Friends\' activity rows');
  const day = (zone, saved, value) => {
    const ctx = { TZ: zone, okZone: z => !!z, onAccount: [], Intl, Date };
    vm.createContext(ctx);
    return vm.runInContext(src + `\nuseZone(${JSON.stringify(saved)}); shortDay(${JSON.stringify(value)})`, ctx).replace(/\s/g, ' ');
  };
  const at = '2026-12-24T23:37:04Z';
  assert.equal(day(undefined, null, at), '25 Dec 2026');
  assert.equal(day('UTC', null, at), '25 Dec 2026');
  assert.equal(day('Australia/Sydney', null, at), '25 Dec 2026');
  assert.equal(day('UTC', 'UTC', at), '24 Dec 2026', 'a zone saved on the account is respected');
  assert.equal(day('America/New_York', null, at), '24 Dec 2026');
  assert.equal(day('America/New_York', null, '2026-12-25'), '25 Dec 2026', 'plain days never shift');
});

test('no page hard-codes the games count outside data-game-count', () => {
  for (const f of fs.readdirSync(path.join(root, 'pages'))) {
    const rest = read('pages/' + f).replace(/<(\w+) data-game-count>10,000\+<\/\1>/g, '');
    assert.doesNotMatch(rest, /\b10[,. ]?000\b|\b10k\b|ten thousand/i, f);
  }
  assert.match(read('pages/download.html'), /across <span data-game-count>10,000\+<\/span> PC games/);
});

test('the download page fills the live games count and keeps the fallback if the API fails', async () => {
  const src = between('function showGameCount', 'pages.games = ');
  const render = async answer => {
    const count = { textContent: '10,000+' }, asked = [];
    const ctx = {
      pages: {}, nf, API: '/api/v1', fillDownload() {},
      $: () => null,
      $$: s => s === '[data-game-count]' ? [count] : [],
      fetch: async url => { asked.push(url); return answer(); },
    };
    vm.createContext(ctx);
    vm.runInContext(src, ctx);
    await ctx.pages.download();
    await new Promise(setImmediate);
    assert.deepEqual(asked, ['/api/v1/games/count']);
    return count.textContent;
  };
  const ok = body => () => ({ ok: true, json: async () => body });
  assert.equal(await render(ok({ total: 9834 })), '9,834');
  assert.equal(await render(ok({})), '10,000+');
  assert.equal(await render(() => ({ ok: false })), '10,000+');
  assert.equal(await render(() => { throw new Error('offline'); }), '10,000+');
  assert.equal(await render(() => ({ ok: true, json: async () => { throw new Error('not JSON'); } })), '10,000+');
});

test('3: game art sits uncropped in a 16:9 frame at every width', () => {
  assert.match(site, /\.gp-art\{[^}]*max-width:320px[^}]*aspect-ratio:16\/9[^}]*overflow:hidden/);
  assert.match(site, /\.gp-art img\{width:100%;height:100%;max-height:none;[^}]*object-fit:contain/);
  for (const css of [site, optd]) {
    for (const rule of css.match(/[^{}]*\.gp-art[^{}]*\{[^}]*\}/g) || []) assert.doesNotMatch(rule, /object-fit:cover|height:\d+px/);
  }
});

test('4: games without stats get one compact prompt', async () => {
  const out = await renderGame(game({ min_players: 5 }));
  assert.equal((out.html.match(/gp-stats/g) || []).length, 2, 'one panel: gp-stats gp-stats-empty');
  assert.doesNotMatch(out.html, /—<\/b>/);
  assert.match(out.html, /once 5 people have played this with Fraglink\./);
  assert.match(out.html, /href="\/download">Get Fraglink</);
  const signed = await renderGame(game(), { signedIn: true });
  assert.match(signed.html, /once someone plays this with Fraglink\./);
  assert.doesNotMatch(signed.html, /Get Fraglink/);
});

test('4: Show more appears only when the description is cut off', async () => {
  const d = game({ description: 'Words.' });
  assert.match((await renderGame(d)).html, /data-gp-more hidden>/);
  assert.equal((await renderGame(d)).more.hidden, true);
  const long = await renderGame(d, { clipped: true });
  assert.equal(long.more.hidden, false);
  long.about.scrollHeight = 80;
  long.resize();
  assert.equal(long.more.hidden, true, 'rechecked on resize');
});

test('5: phones get one pager and untruncated genre text', () => {
  assert.match(optd, /\.pager \.pginfo-d,\.pager \.pgs-d\{display:none\}/);
  const rule = optd.match(/\.gsub-m\{display:block[^}]*\}/)[0];
  assert.match(rule, /white-space:normal;overflow:visible;text-overflow:clip;line-height:1\.35/);
  assert.match(optd, /\.gname-m a\{min-width:0/);
  const src = between('const genre = g.genre', 'return `<tr><td class="rk">');
  const sub = g => vm.runInNewContext(`(g => { ${src} return sub; })`)(g);
  assert.equal(sub({ genre: 'RPG', plat: 'Windows' }), 'RPG');
  assert.equal(sub({ genre: 'RPG', plat: 'Linux' }), 'RPG · Linux');
  assert.equal(sub({ genre: '—', plat: 'Windows' }), 'Windows');
});

test('6: the News panel never repeats "News" as its source', async () => {
  const news = [{ title: 'Patch', url: '', at: null }];
  for (const src of ['News', ' news ', null]) {
    const { html } = await renderGame(game({ news, news_source: src }));
    assert.doesNotMatch(html, /<span class="more">\s*news\s*<\/span>/i);
  }
  assert.match((await renderGame(game({ news, news_source: 'Official news' }))).html, /<span class="more">Official news<\/span>/);
});

test('7: Games list and grid names and list icons are larger', () => {
  assert.match(optd, /table\.gl td\.g a,\.gname-m a\{font-size:14px;font-weight:600\}/);
  assert.match(optd, /table\.gl td\.g \.gi img\.ic,table\.gl td\.g \.gi > \.gi\{width:28px;height:28px/);
  assert.match(optd, /table\.gl td\.g img\{width:28px !important;height:28px !important\}/);
  assert.match(site, /\.gcard b\{display:block;font-size:14px;font-weight:600\}/);
});

test('8: the Playing line links icon and name together, escaped, without nesting', () => {
  const ctx = {
    esc, encodeURIComponent,
    icon: () => '<img src="i.png" alt="">',
    listenText: () => '', listenStatusHtml: () => '', playMins: () => '47 min',
  };
  vm.createContext(ctx);
  vm.runInContext([
    app.match(/^const isUnlisted.*$/m)[0],
    between('function presenceLine', 'function genreParts'),
    between('function slugifyGame', 'function gameLink'),
  ].join('\n'), ctx);
  const line = p => ctx.presenceLine({ status: 'online', session_started_at: 'x', ...p }, true).html;
  const html = line({ game_id: 'wow_forever', game_name: 'A <b> "Game"' });
  assert.match(html, /^<span class="st-verb">Playing <\/span><a class="pres-game" href="\/games\/wow-forever"><img[^>]*><span class="st-txt">A &lt;b&gt; &quot;Game&quot;<\/span><\/a><span class="tm"> · 47 min<\/span>$/);
  for (const p of [{ game_id: 'unlisted', game_name: 'x' }, { game_name: 'x' }]) assert.doesNotMatch(line(p), /<a /);

   // The home card, profile header and friend lists use it, and none wraps it in a link.
  assert.equal((app.match(/presenceLine\(/g) || []).length, 4);
  assert.doesNotMatch(app, /<a\b[^>]*>(?:(?!<\/a>)[^`])*\$\{[^}]*(?:presenceHtml|line\.html)/);
  assert.match(optd, /a\.pres-game:hover \.st-txt\{text-decoration:underline\}/);
  assert.match(optd, /a\.pres-game:focus-visible\{outline:2px solid var\(--or\);outline-offset:2px/);
});
