'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const read = f => fs.readFileSync(path.join(root, f), 'utf8');
const app = read('static/assets/app.js');
const site = read('static/assets/site.css');
const home = read('pages/index.html');

test('homepage screenshot opens in a dialog and keeps the image link as a no-JS fallback', () => {
  assert.match(home, /<a class="appshot" href="\/assets\/shot42-friends\.png" data-shotbox aria-haspopup="dialog">/);
  assert.match(home, /data-shotbox/); // retro look: no visible "Click to expand" label
  assert.match(app, /a\.appshot\[data-shotbox\]/);
  assert.match(app, /showModal\(\)/);
  assert.match(app, /shot42|link\.getAttribute\("href"\)/);
  assert.match(app, /aria-label="Close screenshot"/);
  assert.match(app, /addEventListener\("close"/);
  assert.match(app, /trigger\.focus\(/);
  assert.match(site, /dialog\.shotbox::backdrop\{/);
  assert.match(site, /html\.shotbox-open,html\.shotbox-open body\{overflow:hidden\}/);
});
