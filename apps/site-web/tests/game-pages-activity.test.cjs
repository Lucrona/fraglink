const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const root = path.join(__dirname, '..');
const read = p => fs.readFileSync(path.join(root, p), 'utf8');
/* the live layout: the retro blocks are covered by retro-live-theme.test.cjs */
const app = read('static/assets/app.js').replace(/\/\* retro:start \*\/[\s\S]*?\/\* retro:end \*\//g, "");
const site = read('static/assets/site.css');
const between = (from, to) => {
  const a = app.indexOf(from), b = app.indexOf(to, a);
  assert.ok(a >= 0 && b > a, `missing ${from} .. ${to}`);
  return app.slice(a, b);
};
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

function panel(name, data) {
  const ctx = {
    esc, encodeURIComponent, ZONE: 'Australia/Sydney',
    weekHours: g => g.tenths_7d ? (g.tenths_7d / 10).toFixed(1) + ' h' : '–',
    totalLabel: m => m + 'm', durShort: s => s + 's',
    friendListAvatar: () => '<span class="av"></span>',
    dayKey: d => new Date(d).toISOString().slice(0, 10),
    dateFmt: { format: () => '21 Dec' }, fullDate: { format: () => '21 Dec 2001' },
  };
  vm.createContext(ctx);
  vm.runInContext(between('const clock = iso', 'function hideYourActivity'), ctx);
  return ctx.yourActivityHtml(name, data);
}
const mine = extra => ({
  game_id: 'wow', handle: 'me', played: true, app_linked: true, total_min: 5, tenths_7d: 0, minutes_7d: 0,
  last_played_at: new Date().toISOString(), last_session_s: 9,
  recent: [{ started_at: new Date().toISOString(), duration_s: 9 }],
  friends: [{ handle: 'f', display_name: '<F>', total_min: 7 }], ...extra,
});

test('Your activity shows four stats, sessions, friends and WoW links only for WoW', () => {
  const html = panel('World of Warcraft', mine({}));
  assert.match(html, /View my activity →/);
  assert.match(html, /href="\/u\/me\/activity"/);
  for (const label of ['Your playtime (incl. /played)', 'Past 7 days', 'Last played', 'Last session', 'Recent sessions', 'Friends who play'])
    assert.ok(html.includes(label), label);
  assert.match(html, /<b>0 h<\/b><span>Past 7 days/);
  assert.match(html, /title="Only friends whose game history is visible to you are shown\."/);
  assert.match(html, /&lt;F&gt;/);
  assert.match(html, /href="\/connect\/wow">Import WoW \/played →/);
  assert.match(html, /href="\/connect\/battlenet">Linked characters →/);
  const other = panel('Satisfactory', mine({ game_id: 'satisfactory', recent: [], friends: [] }));
  assert.doesNotMatch(other, /\/played|Linked characters|ya-foot|ya-cols/);
});

test('never played: one prompt, with Download only for someone who never had the app', () => {
  const never = panel('Satisfactory', mine({ game_id: 'satisfactory', played: false, app_linked: false }));
  assert.match(never, /You haven't tracked Satisfactory yet/);
  assert.match(never, /href="\/download">Download Fraglink/);
  const linked = panel('Satisfactory', mine({ game_id: 'satisfactory', played: false, app_linked: true }));
  assert.doesNotMatch(linked, /Download Fraglink/);
  assert.doesNotMatch(linked, /ya-stats/);
});

test("a friend's game is one icon-and-name link, or plain text when it has no page", () => {
  const ctx = { esc, encodeURIComponent, icon: () => '<img>' };
  vm.createContext(ctx);
  vm.runInContext([
    app.match(/^const isUnlisted.*$/m)[0],
    between('function slugifyGame', 'function gameLink'),
    between('function friendGameHtml', 'function iconLink'),
  ].join('\n'), ctx);
  assert.equal(ctx.friendGameHtml('wow_forever', 'A "B"'),
    '<a class="glink fgame" href="/games/wow-forever" title="A &quot;B&quot;"><img><span>A &quot;B&quot;</span></a>');
  for (const id of ['unlisted', 'manual:x', null]) assert.equal(ctx.friendGameHtml(id, '<x>'), '&lt;x&gt;');
  // both Friends cards go through it
  assert.equal((app.match(/friendGameHtml\(/g) || []).length, 3);
});

test('a live update lists friends in the same order as the first paint', () => {
  const ctx = {};
  vm.createContext(ctx);
  vm.runInContext(between('function homeFriendOrder', 'const homeGameIds'), ctx);
  const f = (display_name, status, game_name) => ({ display_name, presence: { status, game_name } });
  const list = [f('amy', 'offline'), f('Bo', 'away'), f('cy', 'online'), f('dee', 'away', 'X'), f('Al', 'online', 'Y')];
  assert.equal(ctx.homeFriendOrder(list).map(x => x.display_name).join(), 'Al,dee,cy,Bo,amy');
  assert.match(app, /const list = homeFriendOrder\(raw\);/);
});

test('game page layout and /games rows', () => {
  assert.match(site, /\.gp \.g2v\{display:grid;grid-template-columns:minmax\(0,1\.85fr\) minmax\(0,1fr\);gap:20px;align-items:start\}/);
  assert.match(site, /\.stats\.gp-stats > div:first-child\{grid-column:1\/-1\}/);
  const games = between('pages.games = async', 'pages.players = async');
  assert.doesNotMatch(games, /await loadIcons/);
});
