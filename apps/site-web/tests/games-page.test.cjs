const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const page = fs.readFileSync(path.join(root, 'pages/games.html'), 'utf8');
/* the live layout: the retro blocks are covered by retro-live-theme.test.cjs */
const app = fs.readFileSync(path.join(root, 'static/assets/app.js'), 'utf8').replace(/\/\* retro:start \*\/[\s\S]*?\/\* retro:end \*\//g, "");
const admin = fs.readFileSync(path.join(root, 'static/assets/admin.js'), 'utf8');
const css = fs.readFileSync(path.join(root, 'static/assets/site.css'), 'utf8');

test('locked nav is Home Games Download FAQ when signed out, and Home Profile Games Download when signed in', () => {
  assert.match(layout, /<nav class="nav" id="site-nav"><a href="\/">Home<\/a><a href="\/games">Games<\/a><a href="\/download">Download<\/a><a href="\/faq">FAQ<\/a><\/nav>/);
  assert.match(layout, /Sign in/);
  assert.match(layout, /Get Fraglink/);
  assert.doesNotMatch(layout, />Players</);
  const start = app.indexOf('function navItems');
  const hdr = app.slice(start, app.indexOf('async function logout'));
  assert.match(hdr, /\["profile", "\/u\/" \+ encodeURIComponent\(u\.handle\), "Profile"\]/);
  assert.match(hdr, /\["faq", "\/faq", "FAQ"\]/);
  assert.match(hdr, /Find a player/);
  assert.match(hdr, /<a href="\/faq">FAQ<\/a>/);
  assert.doesNotMatch(hdr, /\["friends", "\/friends", "Friends"\]/);
});

test('games directory defaults to list view with search, genre, sort, pagination and a missing-game request', () => {
  assert.match(page, /page: games/);
  assert.match(page, /id="games-q"/);
  assert.match(page, /id="games-genre"/);
  assert.match(page, /id="games-sort"/);
  assert.match(page, /data-view="list"/);
  assert.match(page, /data-view="grid"/);
  assert.match(page, /Request a missing game/);
  assert.match(page, /id="games-req"/);
  assert.match(page, /cf-turnstile/);
  assert.match(page, /data-pager/);
  assert.match(app, /pages\.games = async/);
  assert.match(app, /\/games\/catalogue/);
  assert.match(app, /\/games\/tab/);
  const home = app.slice(app.indexOf('pages.home = async'), app.indexOf('pages.games = async'));
  assert.match(home, /h\.game_count/);
  assert.match(home, /\/games\/count/);
  assert.doesNotMatch(home, /await fetch\(API \+ "\/games\/catalogue"\)/);
  assert.doesNotMatch(home, /\/games\/catalogue/);
  assert.match(app, /Most played · past 7 days/);
  assert.match(app, /cold = rows\.filter/);
  assert.match(app, /\/games\/requests/);
  assert.match(css, /\.gpage/);
  assert.match(css, /\.viewtog/);
});

test('admin games page has a change log and a requests queue', () => {
  assert.match(admin, /#games\/log/);
  assert.match(admin, /async function gamesLog/);
  assert.match(admin, /\/admin\/games-history/);
  assert.match(admin, /Hide from \/games/);
  assert.match(admin, /Add a public note/);
  assert.match(admin, /Open in Change log/);
  assert.match(admin, /#games\/requests/);
  assert.match(admin, /async function gamesRequests/);
  assert.match(admin, /\/admin\/game-requests/);
  assert.match(admin, /Approve and add/);
});

test('one generic game page template, no screenshots or extras toggle', () => {
  const one = fs.readFileSync(path.join(root, 'pages/games-one.html'), 'utf8');
  assert.match(one, /page: game/);
  assert.match(one, /data-game-root/);
  assert.match(app, /pages\.game = async/);
  assert.match(app, /api\("\/games\/page\/"/);
  assert.match(app, /Missing info\?/);
  assert.match(app, /Top players/);
  assert.match(app, /Game info/);
  assert.doesNotMatch(app.slice(app.indexOf('pages.game = async'), app.indexOf('pages.login')), /Screenshots|wow-version-switch|data-extras|Retail\/Forever/);
  assert.doesNotMatch(one, /Screenshots|toggle|wow-version-switch/i);
  assert.match(css, /\.gp-art/);
  assert.match(css, /\.gp-stats/);
});

test('game names and icons link to /games/<slug> on profiles, friends, activity, search and updates', () => {
  assert.match(app, /function gameHref/);
  assert.match(app, /function gameLink/);
  assert.match(app, /function iconLink/);
  assert.match(app, /gameLink\(g\.game_id, g\.name\)/);
  assert.match(app, /iconLink\(p\.game_id, p\.game_name\)/);
});

test('admin can edit game page info and a news feed URL', () => {
  assert.match(admin, /id="gpage"/);
  assert.match(admin, /News feed URL/);
  assert.match(admin, /\/admin\/games\/" \+ encodeURIComponent\(id\) \+ "\/page"/);
  assert.match(admin, /news_feed_url/);
});

test('game page shows a description, tidy empty fallbacks, and never hides the layout', () => {
  const start = app.indexOf('pages.game = async');
  const body = app.slice(start, app.indexOf('pages.login'));
  assert.match(body, /gp-about/);
  assert.match(body, /From Wikipedia/);
  assert.match(body, /description_source/);
  assert.match(body, /No news for this game yet/);
  assert.match(body, /We don't have store or catalogue info/);
  assert.match(body, /Hours and player counts show up once someone plays this/);
  assert.match(body, /d\.min_players/);
  assert.doesNotMatch(body, /No public players this week yet/);
  assert.match(body, /data-gp-tries/);
  assert.match(css, /\.gp-about/);
});

test('admin can edit a short description on the game page', () => {
  assert.match(admin, /name="description"/);
  assert.match(admin, /description: f\.description\.value\.trim/);
});

test('game page can show an official or store link, hidden when missing', () => {
  const start = app.indexOf('pages.game = async');
  const body = app.slice(start, app.indexOf('pages.login'));
  assert.match(body, /gp-store/);
  assert.match(body, /rel="noopener nofollow"/);
  assert.match(body, /d\.store && d\.store\.url/);
  assert.match(admin, /name="official_url"/);
});
