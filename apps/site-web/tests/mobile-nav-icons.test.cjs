'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'option-d.css'), 'utf8');
const site = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const download = fs.readFileSync(path.join(root, 'pages', 'download.html'), 'utf8');
const changelog = fs.readFileSync(path.join(root, 'pages', 'changelog.html'), 'utf8');

test('mobile drawer markup, inert closed controls, and no 390px overflow hack', () => {
  assert.match(layout, /id="site-drawer"/);
  assert.match(layout, /aria-controls="site-drawer"/);
  assert.match(layout, /viewport-fit=cover/);
  assert.match(app, /function openNavDrawer/);
  assert.match(app, /function closeNavDrawer/);
  assert.match(app, /setAttribute\("inert"/);
  assert.match(app, /Sign out/);
  assert.match(css, /@media \(max-width:768px\)/);
  assert.match(css, /\.nav-drawer\{[^}]*width:min\(360px,100vw\)/);
  assert.match(css, /height:100dvh/);
  assert.match(css, /body\.nav-open \.nav-drawer\{transform:none/);
  assert.match(css, /prefers-reduced-motion:reduce/);
  assert.doesNotMatch(site, /\.wrap\{max-width:100%;overflow-x:hidden\}/);
  assert.doesNotMatch(css, /max-width:390px\)\{\s*\.wrap\{[^}]*overflow-x:hidden/);
});

test('profile connection icons are buttons with popovers, and Spotify stays Linked', () => {
  assert.match(app, /function connIconsHtml/);
  assert.match(app, /<button type="button" class="conn-ico"/);
  assert.match(app, /aria-expanded/);
  assert.match(app, /aria-controls/);
  assert.match(app, /View \$\{esc\(nm\)\} profile/);
  assert.match(app, /connVerified/);
  assert.match(css, /\.conn-ico\{[^}]*width:34px;height:34px/);
  assert.match(css, /#C7D5E0/);
  assert.match(css, /#38A9FF/);
  assert.match(css, /#8895FF/);
  assert.match(css, /#1ED760/);
  assert.match(css, /\.pbanner\{[^}]*overflow:visible/);
  assert.match(css, /\.pbanner \.art\{[^}]*overflow:hidden/);
  assert.match(site, /\.pbanner\{[^}]*overflow:visible/);
});

test('recent games mobile rows beat generic table rules, and All games links to the games page', () => {
  assert.match(css, /table\.ct tr\.rg-row td\.n\.rg-when[^}]*display:none !important/);
  assert.match(css, /table\.ct tr\.rg-row td\.n\.rg-week[^}]*grid-column:2 !important/);
  assert.match(css, /table\.ct tr\.rg-row td\.n\.rg-tot[^}]*grid-column:2 !important/);
  assert.match(app, /href="\/u\/\$\{encodeURIComponent\(p\.handle\)\}\/games">All \$\{nf\.format\(p\.games_total \|\| topGames\.length\)\} games/);
  assert.doesNotMatch(app, /href="#" data-ptab="games"/);
  assert.match(css, /table\.gl tr\{grid-template-columns:minmax\(0,1fr\) auto !important\}/);
  assert.match(css, /table\.gl td\.rk\{display:none !important\}/);
  assert.match(css, /table\.gt td\.g\{display:table-cell;vertical-align:middle/);
  assert.match(css, /@media \(min-width:769px\)\{\s*table\.gt td\.g > \.gi,table\.gt td\.g > img\{[^}]*margin-right:11px/);
});

test('download copy link, changelog heading, and mobile table hooks exist', () => {
  assert.match(download, /data-copy-dl/);
  assert.match(download, /Copy download link/);
  assert.match(download, /Open this link on your Windows PC to install Fraglink/);
  assert.match(app, /https:\/\/playfraglink.com\/download/);
  assert.match(changelog, /<h1>Changelog<\/h1>/);
  assert.match(app, /friends-filters/);
  assert.match(app, /pgs-m/);
  assert.match(css, /ol\.steps,\.steps\{grid-template-columns:1fr !important\}/);
});
