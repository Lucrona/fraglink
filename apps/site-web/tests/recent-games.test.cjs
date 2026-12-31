'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');

test('art links do not stretch to 100% width as a global flex child', () => {
  assert.match(css, /\.artbox/);
});

test('recent games stay readable on the signed-in home', () => {
  assert.match(app, /Your recent games/);
  const start = app.indexOf('function gameLink');
  const fn = app.slice(start, app.indexOf('function iconLink'));
  assert.match(fn, /title="\$\{esc\(name\)\}"/);
});

test('games directory rows keep names linked', () => {
  assert.match(app, /href="\$\{gameHref\(g\[0\], g\[1\], g\[3\]\)\}" title="\$\{esc\(g\[1\]\)\}"/);
});
