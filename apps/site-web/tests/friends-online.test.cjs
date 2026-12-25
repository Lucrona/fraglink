'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');
const changelog = fs.readFileSync(path.join(__dirname, '..', 'pages', 'changelog.html'), 'utf8');

function avatarHelpers() {
  const start = app.indexOf('const esc =');
  const glyphs = app.indexOf('const PRESET_GLYPHS');
  const avatarFn = app.indexOf('function avatar(');
  const homeFn = app.indexOf('function homeFriendAvatar(');
  const afterHome = app.indexOf('\nconst artUrl', homeFn);
  assert.ok(start >= 0 && glyphs > start && avatarFn > glyphs && homeFn > avatarFn && afterHome > homeFn);
  const src = [
    app.slice(start, app.indexOf('\n', start)),
    app.slice(app.indexOf('const initial ='), app.indexOf('\n', app.indexOf('const tint ='))),
    app.slice(glyphs, app.indexOf('\n', glyphs)),
    app.slice(avatarFn, afterHome),
  ].join('\n');
  return vm.runInNewContext(src + '; ({ avatar, friendListAvatar, homeFriendAvatar, PRESET_GLYPHS })');
}

function homeFriendsBlock() {
  const start = app.indexOf('// Friends online: one continuous list');
  assert.ok(start >= 0, 'home Friends online renderer is present');
  const end = app.indexOf('// Friends leaderboard', start);
  assert.ok(end > start);
  return app.slice(start, end);
}

test('home Friends online uses a tight status-dot row, not the old pills and summary', () => {
  const block = homeFriendsBlock();
  assert.match(block, /homeFriendAvatar\(f, name, st, stLabel\)/);
  assert.match(block, /homeFriendAvatar\(f, name, "offline", "Offline"\)/);
  assert.doesNotMatch(block, /<span class="av">\$\{initial\(name\)\}<\/span>/);
  assert.match(app, /class="dot \$\{st\}" title="\$\{esc\(stLabel\)\}"/);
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

test('home Friends online renders preset and uploaded avatars, not only a tinted initial', () => {
  const { homeFriendAvatar, PRESET_GLYPHS } = avatarHelpers();
  const preset = homeFriendAvatar({ handle: 'cara', avatar: { kind: 'preset', preset: 3 } }, 'Cara', 'online', 'Online');
  assert.match(preset, /class="fa has-av"/);
  assert.match(preset, /class="av p c3/);
  assert.ok(preset.includes(PRESET_GLYPHS[3]));
  assert.match(preset, /class="dot online" title="Online"/);
  assert.doesNotMatch(preset, /<span class="av">C<\/span>/);

  const uploaded = homeFriendAvatar({
    handle: 'drew',
    avatar: { kind: 'upload', url_32: '/api/v1/avatars/u/hash-32.webp', url_64: '/api/v1/avatars/u/hash-64.webp', url_184: '/api/v1/avatars/u/hash-184.webp' },
  }, 'Drew', 'playing', 'Playing');
  assert.match(uploaded, /class="fa has-av"/);
  assert.match(uploaded, /<img src="\/api\/v1\/avatars\/u\/hash-32\.webp"/);
  assert.match(uploaded, /class="dot playing" title="Playing"/);
  assert.doesNotMatch(uploaded, /<span class="av">D<\/span>/);

  const missing = homeFriendAvatar({ handle: 'erin' }, 'Erin', 'away', 'Away');
  assert.match(missing, /<span class="av">E<\/span>/);
  assert.match(missing, /class="dot away" title="Away"/);
  assert.doesNotMatch(missing, /has-av/);

  const offline = homeFriendAvatar({
    handle: 'finn',
    avatar: { kind: 'upload', url_32: '/api/v1/avatars/u/off-32.webp', url_64: '/api/v1/avatars/u/off-64.webp', url_184: '/api/v1/avatars/u/off-184.webp' },
  }, 'Finn', 'offline', 'Offline');
  assert.match(offline, /<img src="\/api\/v1\/avatars\/u\/off-32\.webp"/);
  assert.match(offline, /class="dot offline" title="Offline"/);
});

test('home Friends online CSS matches the approved tight layout and stays scoped', () => {
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.playing\{background:#4cc94c/);
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.online\{background:#6ea0cc\}/);
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\.away\{background:#e6a93a\}/);
  assert.match(css, /\.home42 \.fr42 \.fa\{[^}]*overflow:visible/);
  assert.match(css, /\.home42 \.fr42 \.fa\.has-av\{background:none;border:0;padding:0\}/);
  assert.match(css, /\.home42 \.fr42 \.fa \.dot\{[^}]*z-index:1/);
  assert.match(css, /\.home42 \.fr42 \.gm \.line\{display:flex;align-items:baseline;gap:5px;min-width:0;flex:0 1 auto\}/);
  assert.match(css, /\.home42 \.fr42 \.gm \.tm\{flex:none;margin-left:0;[^}]*border-bottom:0\}/);
  assert.doesNotMatch(css, /\.home42 \.fhd\{/);
  assert.doesNotMatch(css, /\.home42 \.fr42 \.st\{/);
  // The /friends page still uses the shared pill/status styles, not the home tight rules.
  assert.doesNotMatch(css, /(?:^|\n)\.fr42 \.fa \.dot\{/m);
});

test('the /friends page renderer shows Spotify listening instead of plain online', () => {
  const start = app.indexOf('function friendRow(f, opts)');
  assert.ok(start >= 0);
  const end = app.indexOf('pages.settings = async () => {', start);
  const block = app.slice(start, end);
  assert.doesNotMatch(block, /class="dot /);
  assert.doesNotMatch(block, /stLabel/);
  assert.match(block, /class="fr" data-h="/);
  assert.match(block, /friendListAvatar\(f\.avatar, 32, f\.handle, f\.display_name \|\| f\.handle\)/);
  assert.match(block, /friendListAvatar\(r\.avatar, 32, r\.handle, r\.display_name \|\| r\.handle\)/);
  assert.match(block, /listenText\(p\)/);
  assert.match(block, /class="listen-st"/);
  assert.match(block, /Listening to /);
  assert.match(css, /\.fr \.listen-st\{[^}]*color:#1db954/);
});

test('/friends and profile Friends cards render uploaded and preset avatars', () => {
  const { friendListAvatar, PRESET_GLYPHS } = avatarHelpers();
  const preset = friendListAvatar({ kind: 'preset', preset: 0 }, 32, 'cara', 'Cara');
  assert.match(preset, /class="av p c0/);
  assert.ok(preset.includes(PRESET_GLYPHS[0]));
  const uploaded = friendListAvatar({ kind: 'upload', url_32: '/a-32.webp', url_64: '/a-64.webp', url_184: '/a-184.webp' }, 32, 'drew', 'Drew');
  assert.match(uploaded, /<img src="\/a-32\.webp"/);
  const missing = friendListAvatar(null, 32, 'erin', 'Erin');
  assert.match(missing, /class="fa /);
  assert.match(missing, />E</);
  assert.match(app, /friendListAvatar\(f\.avatar, 32, f\.handle, f\.display_name \|\| f\.handle\)/);
  assert.match(css, /\.fr \.av,\.fr \.fa\{width:32px;height:32px;flex:none\}/);
  assert.match(css, /\.flist \.fi \.av,\.flist \.fi \.fa\{width:32px;height:32px;flex:none;box-sizing:border-box\}/);
});

test('changelog mentions the tighter Friends online list', () => {
  assert.match(changelog, /Friends online on the home page is a tighter list: a status dot on the avatar, and the game and session time on one line/);
});
