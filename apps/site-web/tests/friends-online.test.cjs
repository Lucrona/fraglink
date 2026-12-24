'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');
const changelog = fs.readFileSync(path.join(__dirname, '..', 'pages', 'changelog.html'), 'utf8');

function homeFriendsBlock() {
  const start = app.indexOf('// Friends online: one continuous list');
  assert.ok(start >= 0, 'home Friends online renderer is present');
  const end = app.indexOf('// Friends leaderboard', start);
  assert.ok(end > start);
  return app.slice(start, end);
}

test('home Friends online uses a tight status-dot row, not the old pills and summary', () => {
  const block = homeFriendsBlock();
  assert.match(block, /class="dot \$\{st\}" title="\$\{stLabel\}"/);
  assert.match(block, /stLabel = st === "playing" \? "Playing" : st === "away" \? "Away" : "Online"/);
  assert.match(block, /\$\{st === "away" \? "Away" : "Online"\}/);
  assert.match(block, /listenText\(p\)/);
  assert.match(block, /title="\$\{esc\(name\)\}"/);
  assert.match(block, /class="line"/);
  assert.match(block, /class="sep" aria-hidden="true"/);
  assert.match(block, /\+\$\{extra\} more »/);
  assert.match(block, /None of your friends are online\./);
  assert.match(block, /No friends yet\./);
  assert.match(block, /fr-leg/);
  assert.match(block, /In game/);
  assert.doesNotMatch(block, /fr-offh">OFFLINE/);
  assert.match(block, /lastSeen42/);
  assert.match(block, /one continuous list/);
  assert.match(app, /\/friends\/page\?limit=30/);
  assert.doesNotMatch(block, /class="fhd"/);
  assert.doesNotMatch(block, /class="st \$\{st\}"/);
  assert.doesNotMatch(block, /Online, not in a game/);
  assert.doesNotMatch(block, /Away for a bit/);
  // Session time still comes from the existing start timestamp helper, and is omitted when missing.
  assert.match(block, /if \(!p\.game_name \|\| !p\.session_started_at\) return ""/);
  assert.match(block, /time \? `<span class="sep"/);
});

test('home Friends online CSS matches the approved tight layout and stays scoped', () => {
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.playing\{background:#4cc94c/);
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.online\{background:#6ea0cc\}/);
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.away\{background:#e6a93a\}/);
  assert.match(css, /\.home42 \.fr42 \.gm \.line\{display:flex;align-items:baseline;gap:5px;min-width:0;flex:0 1 auto\}/);
  assert.match(css, /\.home42 \.fr42 \.gm \.tm\{flex:none;margin-left:0;[^}]*border-bottom:0\}/);
  assert.doesNotMatch(css, /\.home42 \.fhd\{/);
  assert.doesNotMatch(css, /\.home42 \.fr42 \.st\{/);
  // The /friends page still uses the shared pill/status styles, not the home tight rules.
  assert.doesNotMatch(css, /(?:^|\n)\.fr42 \.fa \.dot\{/m);
});

test('the /friends page renderer is unchanged', () => {
  const start = app.indexOf('function friendRow(f, opts)');
  assert.ok(start >= 0);
  const end = app.indexOf('pages.settings = async () => {', start);
  const block = app.slice(start, end);
  assert.doesNotMatch(block, /class="dot /);
  assert.doesNotMatch(block, /stLabel/);
  assert.match(block, /class="fr" data-h="/);
});

test('changelog mentions the tighter Friends online list', () => {
  assert.match(changelog, /Friends online on the home page is a tighter list: a status dot on the avatar, and the game and session time on one line/);
});
