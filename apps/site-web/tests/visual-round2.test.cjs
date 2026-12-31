'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
const app = fs.readFileSync(path.join(root, 'static/assets/app.js'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages/index.html'), 'utf8');
const games = fs.readFileSync(path.join(root, 'pages/games.html'), 'utf8');

test('short playtimes show minutes, longer ones hours', () => {
  const src = app.slice(app.indexOf('function playtimeLabel'), app.indexOf('/* Whole-hour totals'));
  const playtimeLabel = vm.runInNewContext(src + '; playtimeLabel', { Intl });
  assert.equal(playtimeLabel(0), '0 h');
  assert.equal(playtimeLabel(0.5), '<1 min');
  assert.equal(playtimeLabel(23), '23 min');
  assert.equal(playtimeLabel(84), '1.4 h');
});

test('screenshot, connection labels, member date and capped friends list are in the site', () => {
  assert.match(home, /data-shotbox/); // retro look: no visible "Click to expand" label
  assert.match(games, /id="games-req"/);
  assert.doesNotMatch(app, /conn-vt/);
  assert.match(app, /<span class="conn-ok">✓ Verified<\/span>/);
  assert.match(app, /<span class="conn-linked">Linked<\/span>/);
  assert.match(app, /kv\("Member since"/);
  assert.match(app, /const FRIEND_CAP = 12;/);
});
