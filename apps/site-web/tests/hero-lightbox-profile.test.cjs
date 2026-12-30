'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const read = f => fs.readFileSync(path.join(root, f), 'utf8');
const app = read('static/assets/app.js');
const site = read('static/assets/site.css');
const optionD = read('static/assets/option-d.css');
const home = read('pages/index.html');

test('homepage screenshot opens in a dialog and keeps the image link as a no-JS fallback', () => {
  assert.match(home, /<a class="appshot" href="\/assets\/shot42-friends\.png" data-shotbox aria-haspopup="dialog">/);
  assert.match(home, /Click to expand<\/span>/);
  assert.match(app, /a\.appshot\[data-shotbox\]/);
  assert.match(app, /showModal\(\)/);
  assert.match(app, /shot42|link\.getAttribute\("href"\)/);
  assert.match(app, /aria-label="Close screenshot"/);
  assert.match(app, /addEventListener\("close"/);
  assert.match(app, /trigger\.focus\(/);
  assert.match(optionD, /dialog\.shotbox::backdrop\{background:rgba\(8,9,10,\.86\)\}/);
  assert.match(optionD, /html\.shotbox-open,html\.shotbox-open body\{overflow:hidden\}/);
  assert.match(optionD, /dialog\.shotbox \.shotbox-x:focus-visible,a\.appshot:focus-visible\{outline:2px solid var\(--or\)/);
});

test('hero photos stop upscaling past 1920 px and fade into the page background', () => {
  for (const css of [site, optionD]) {
    const block = css.slice(css.indexOf('@media (min-width:1921px)'));
    assert.ok(block.startsWith('@media (min-width:1921px)'), 'wide-screen hero rule missing');
    assert.match(block, /\.hero \.bg,\.dlhero \.bg\{left:50%;right:auto;width:1920px;max-width:1920px/);
    assert.match(block, /mask-image:linear-gradient\(90deg,transparent 0,#000 12%,#000 88%,transparent 100%\)/);
  }
  // Phones keep the full-width cover crop.
  assert.match(optionD, /@media \(max-width:768px\)/);
});

test('Most played card is not centred by the miniprofile .mp rules', () => {
  assert.match(app, /sec\("Most played"[\s\S]*?"mp"\)/);
  assert.doesNotMatch(site, /(^|[},\s])\.mp\{[^}]*text-align:center/);
  assert.match(site, /\.body\.mp\{text-align:center\}/);
  assert.match(site, /\.body\.mp\{display:block;text-align:center\}/);
});
