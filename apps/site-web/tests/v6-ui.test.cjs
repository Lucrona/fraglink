'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages', 'index.html'), 'utf8');
const build = fs.readFileSync(path.join(root, 'build.py'), 'utf8');

test('navbar logo is 28px and the BETA badge sits inline beside the wordmark', () => {
  assert.match(layout, /width="132" height="28"/);
  assert.match(css, /\.logo img\{height:28px;width:auto\}/);
  assert.match(css, /\.logo \.beta\{position:static;transform:none;/);
  assert.doesNotMatch(css, /\.logo \.beta\{position:absolute/);
  const nav = layout.match(/<nav class="nav">[\s\S]*?<\/nav>/)[0];
  assert.doesNotMatch(nav, /Media/);
  assert.doesNotMatch(app, /\["media", "\/media", "Media"\]/);
});

test('official slogan is Time well played. on the landing hero and in metadata', () => {
  assert.match(home, /Time well played\./);
  assert.match(home, /class="slogan-line"/);
  assert.match(build, /Time well played\./);
  assert.doesNotMatch(home, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(app, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(css, /PLAY\. CONNECT\. TRACK\./);
});

test('signed-in home, new-user empty state and profile milestones use live labels', () => {
  assert.match(app, /panel\("Your week"/);
  assert.match(app, /Hours per day/);
  assert.match(app, /Most played this week/);
  assert.match(app, /Welcome to Fraglink,/);
  assert.match(app, /Import from Steam/);
  assert.match(app, /Link Battle\.net/);
  assert.match(app, /Add your Gaming Rig/);
  assert.match(app, /sec\("Milestones"/);
  assert.match(app, /Member since/);
  assert.match(app, /Played this week/);
  assert.doesNotMatch(app, /FIRST TIME/);
  assert.doesNotMatch(app, /xfire/i);
});
