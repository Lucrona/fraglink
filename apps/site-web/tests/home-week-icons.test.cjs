'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');

test('signed-in weekly dashboard reads days, total, range and delta from /home/week', () => {
  const card = app.slice(app.indexOf('function yourWeekHtml'), app.indexOf('function watchYourWeek'));
  for (const field of [/wk\.days\.map/, /wk\.tenths/, /wk\.label/, /wk\.prev_tenths/, /wk\.wow_pct/, /wk\.games/]) assert.match(card, field);
});

test('an account that already has the desktop app is not asked to download it', () => {
  assert.match(app, /const hasApp = client\.state === "connected" \|\| client\.state === "tracking" \|\| !!client\.known \|\| !!client\.version;/);
  assert.match(app, /\$\{hasApp \? "" : `<div class="card">/);
});

test('home and profile preload icons for every displayed game list', () => {
  assert.match(app, /iconCache\[g\.game_id\] = g\.icon_path/);
  const home = app.slice(app.indexOf('pages.home = async'), app.indexOf('pages.games = async'));
  for (const list of [/fl\.friends\.forEach/, /act\.items\.forEach/, /wk\.games/, /h\.featured\.top_games/, /mineP\.presence\.game_id/]) assert.match(home, list);
  assert.match(app, /\(p\.recent \|\| \[\]\)\.map\(r => r\.game_id\)/);
});

test('signed-out nav keeps Sign in and Get Fraglink', () => {
  assert.match(layout, />Sign in</);
  assert.match(layout, />Get Fraglink</);
  assert.match(app, />Sign in</);
  assert.match(app, />Get Fraglink</);
});
