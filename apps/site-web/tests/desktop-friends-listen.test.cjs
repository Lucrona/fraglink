const { readFileSync } = require('node:fs');
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const ui = path.join(__dirname, '../../desktop/ui');
const app = readFileSync(path.join(ui, 'app.js'), 'utf8');
const dark = readFileSync(path.join(ui, 'dark.css'), 'utf8');
const flat = readFileSync(path.join(ui, 'themes-flat.css'), 'utf8');

test('friends list Status column shows Song - Artist, hover keeps Listening to', () => {
  assert.match(app, /\$\{L\.track\} - \$\{L\.artist\}/);
  assert.match(app, /const st = listen \? listen : statusText\(f\);/);
  assert.match(app, /const stTip = listen \? \('Listening to ' \+ listen\) : st;/);
  assert.match(app, /c-status\$\{listen \? ' listen' : ''\}" data-tip="\$\{esc\(stTip\)\}">\$\{esc\(st\)\}/);
});

test('own header still says Listening to and can show the Spotify icon', () => {
  assert.match(app, /myListen \? \('Listening to ' \+ myListen\)/);
  assert.match(app, /myListen && txt\.startsWith\('Listening to '\) \? `<i class="st-gi sp">\$\{spotifyIco\(\)\}<\/i>`/);
});

test('game icon mode puts a Spotify icon in the game-icon slot; avatar mode does not', () => {
  assert.match(app, /const showSpotIco = mode === 'game' && !inGame && !!listen;/);
  assert.match(app, /showSpotIco \? `<i class="gi sp">\$\{spotifyIco\(\)\}<\/i>`/);
  assert.match(app, /const av = mode === 'avatar' \? rowAvatar\(f\) : '';/);
  assert.match(app, /fill="#1DB954"/);
  assert.match(dark, /\.c-status\.listen/);
  assert.match(flat, /\.c-status\.listen/);
  assert.match(flat, /data-gm\] > \.gi\.sp/);
});
