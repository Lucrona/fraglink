'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');

test('Spotify listening renderer shows icon and song only, on one line', () => {
  const src = [
    'const esc = s => String(s == null ? "" : s);',
    'const spotifyIco = () => `<svg class="sp-ico"></svg>`;',
    'const isUnlisted = () => false;',
    'const icon = () => "";',
    'const gameHref = () => "";',
    app.slice(app.indexOf('function listenText'), app.indexOf('function qs(')),
  ].join('\n');
  const { listenChip, presenceLine } = vm.runInNewContext(src + '; ({ listenChip, presenceLine })');
  const html = listenChip('Nightcall — Kavinsky');
  assert.match(html, /class="listen-st"/);
  assert.match(html, /sp-ico/);
  assert.match(html, /aria-label="Listening to Nightcall — Kavinsky"/);
  assert.doesNotMatch(html.replace(/<[^>]+>/g, ''), /Listening to/);
  const line = presenceLine({ status: 'online', listening_to: { track: 'Nightcall', artist: 'Kavinsky' } });
  assert.equal(line.kind, 'listen');
  assert.match(line.html, /listen-st/);
  const playing = presenceLine({ status: 'online', game_name: 'Hades', listening_to: { track: 'Nightcall', artist: 'Kavinsky' } });
  assert.equal(playing.kind, 'playing');
  assert.match(css, /#1db954/);
  assert.match(css, /\.listen-st \.line\{[^}]*white-space:nowrap/);
});

test('profile section addresses work, and home news is news only', () => {
  assert.match(app, /\["games", "activity", "friends", "media"\]\.includes\(bits\[1\]\)/);
  for (const id of ['games', 'activity', 'friends', 'media']) assert.ok(app.includes(`"${id}")`), id);
  const home = app.slice(app.indexOf('pages.home = async'), app.indexOf('pages.download ='));
  assert.match(home, /h\.news/);
  assert.doesNotMatch(home, /changelog/);
});
