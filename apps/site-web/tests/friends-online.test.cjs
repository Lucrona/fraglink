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

test('signed-in home Friends card has All, Online and In game filters', () => {
  assert.match(app, /data-ff="all"/);
  assert.match(app, /data-ff="online"/);
  assert.match(app, /data-ff="game"/);
  assert.match(app, /\/friends\/page\?limit=30/);
  assert.match(app, /listenText\(p\)/);
});

test('home Friends online renders preset and uploaded avatars, not only a tinted initial', () => {
  const { homeFriendAvatar, PRESET_GLYPHS } = avatarHelpers();
  const preset = homeFriendAvatar({ handle: 'cara', avatar: { kind: 'preset', preset: 3 } }, 'Cara', 'online', 'Online');
  assert.match(preset, /class="fa has-av"/);
  assert.match(preset, /class="av p c3/);
  assert.ok(preset.includes(PRESET_GLYPHS[3]));
  const uploaded = homeFriendAvatar({
    handle: 'drew',
    avatar: { kind: 'upload', url_32: '/api/v1/avatars/u/hash-32.webp', url_64: '/api/v1/avatars/u/hash-64.webp', url_184: '/api/v1/avatars/u/hash-184.webp' },
  }, 'Drew', 'playing', 'Playing');
  assert.match(uploaded, /<img src="\/api\/v1\/avatars\/u\/hash-32\.webp"/);
});

test('the /friends page renderer shows Spotify listening instead of plain online', () => {
  const start = app.indexOf('function friendRow(f, opts)');
  assert.ok(start >= 0);
  const end = app.indexOf('pages.settings = async () => {', start);
  const block = app.slice(start, end);
  assert.match(block, /class="fr" data-h="/);
  assert.match(block, /friendListAvatar\(f\.avatar, 32, f\.handle, f\.display_name \|\| f\.handle\)/);
  assert.match(block, /listenText\(p\)/);
  assert.match(block, /listenStatusHtml\(listen\)/);
  assert.match(css, /\.listen-st/);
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
  assert.match(app, /friendListAvatar\(f\.avatar, 32, f\.handle, f\.display_name \|\| f\.handle\)/);
});

test('changelog mentions the tighter Friends online list', () => {
  assert.match(changelog, /Friends online on the home page is a tighter list: a status dot on the avatar, and the game and session time on one line/);
});
