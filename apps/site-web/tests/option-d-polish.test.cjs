'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages', 'index.html'), 'utf8');
const download = fs.readFileSync(path.join(root, 'pages', 'download.html'), 'utf8');

test('the retired static hero art stays removed', () => {
  assert.doesNotMatch(home, /hero-art-static\.jpg/);
  assert.doesNotMatch(download, /hero-art-static\.jpg/);
  assert.equal(fs.existsSync(path.join(root, 'static', 'assets', 'hero-art-static.jpg')), false);
});

test('no duplicated "Last played" copy', () => {
  assert.doesNotMatch(app, /Last played " \+ dayLabel/);
});

test('profile activity, friends and recent games keep their rows', () => {
  assert.match(app, /class="fr"><a href=/);
  assert.match(app, /Last session/);
  assert.match(download, /verified|official GitHub Releases/);
  assert.match(css, /\.fr\{display:/);
});
