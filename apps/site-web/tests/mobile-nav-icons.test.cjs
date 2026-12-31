'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const site = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const changelog = fs.readFileSync(path.join(root, 'pages', 'changelog.html'), 'utf8');

test('phones get a device-width viewport and no overflow-hiding hack', () => {
  assert.match(layout, /width=device-width,initial-scale=1/);
  assert.doesNotMatch(site, /\.wrap\{max-width:100%;overflow-x:hidden\}/);
});

test('profile connection icons are buttons with popovers, and Spotify stays Linked', () => {
  assert.match(app, /function connIconsHtml/);
  assert.match(app, /<button type="button" class="conn-ico"/);
  assert.match(app, /aria-expanded/);
  assert.match(app, /aria-controls/);
  assert.match(app, /View \$\{esc\(nm\)\} profile/);
  assert.match(app, /connVerified/);
  assert.match(app, /wireConnIcons\(root\);/);
  for (const tint of ['#C7D5E0', '#38A9FF', '#8895FF', '#1ED760']) assert.ok(app.includes(tint), tint);
  assert.match(site, /\.conn-ico\{[^}]*width:30px;height:30px/);
  // the popover is not clipped by the profile banner
  assert.match(site, /\.ph,\.ph \.inr\{overflow:visible\}/);
});

test('changelog heading is present and profile tabs are not faked', () => {
  assert.match(changelog, /Changelog/);
  assert.doesNotMatch(app, /href="#" data-ptab="games"/);
});
