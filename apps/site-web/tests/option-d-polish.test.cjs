'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8') + '\n' + fs.readFileSync(path.join(root, 'static', 'assets', 'option-d.css'), 'utf8');
/* the live layout: the retro blocks are covered by retro-live-theme.test.cjs */
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8').replace(/\/\* retro:start \*\/[\s\S]*?\/\* retro:end \*\//g, "");
const hero = fs.readFileSync(path.join(root, 'static', 'assets', 'hero.js'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages', 'index.html'), 'utf8');
const download = fs.readFileSync(path.join(root, 'pages', 'download.html'), 'utf8');

test('signed-out hero uses the fraglink fallback, rotation keys, and directional scrim', () => {
  assert.match(home, /hero-fraglink\.webp/);
  assert.match(home, /hero\.js/);
  assert.match(hero, /fraglink_hero_visited/);
  assert.match(hero, /fraglink_hero_last/);
  assert.match(hero, /w: 30/);
  assert.match(css, /rgba\(13,14,16,\.88\)/);
  assert.match(css, /rgba\(13,14,16,\.38\)/);
  assert.match(css, /rgba\(13,14,16,\.56\)/);
  assert.match(css, /brightness\(1\.35\) saturate\(0\.82\)/);
  assert.match(css, /\.hero \.warm,\.dlhero \.warm/);
  assert.match(home, /class="warm"/);
  assert.match(download, /class="warm"/);
  assert.match(css, /object-position:38% center/);
  assert.match(download, /hero-fraglink\.webp/);
  assert.doesNotMatch(home, /hero-art-static\.jpg/);
  assert.doesNotMatch(download, /hero-art-static\.jpg/);
  assert.equal(fs.existsSync(path.join(root, 'static', 'assets', 'hero-art-static.jpg')), false);
  for (const name of ['hero-fraglink.webp', 'hero-sci-fi.webp', 'hero-rpg-mmo.webp', 'hero-survival.webp', 'hero-shooter.webp', 'hero-building-sim.webp']) {
    assert.ok(fs.existsSync(path.join(root, 'static', 'assets', name)), name);
  }
});

test('polish pass removes duplicate copy and keeps profile status and rank styling', () => {
  assert.doesNotMatch(app, /Last played " \+ dayLabel/);
  assert.match(app, /data-ob-hide>Dismiss/);
  assert.match(app, /class="bio"/);
  assert.doesNotMatch(app, /About me<\/h3>/);
  assert.match(app, /See more →/);
  assert.doesNotMatch(app, /See more »/);
  assert.match(css, /\.hero \.hl\{[^}]*background:none/);
  assert.match(css, /\.art-panel \.nums b span\{[^}]*font-size:24px/);
  assert.match(css, /\.art-panel \.nums small\{[^}]*font-size:14px/);
  const shared = fs.readFileSync(path.join(root, 'static', 'assets', 'readable.css'), 'utf8');
  assert.match(shared, /\.hero-status > span\.dot/);
  assert.match(shared, /width:10px;height:10px/);
  assert.match(shared, /width:12px;height:12px/);
  assert.match(shared, /--presence-online:#3DDC84;--presence-away:#FFB020;--presence-offline:#6B7785/);
  assert.match(css, /#F59E0B/);
  assert.match(css, /\.mss \.msbar/);
});

test('profile activity, friends and recent games match the approved row layout', () => {
  assert.match(app, /Played <b>/);
  assert.match(app, /class="t num">\$\{durShort/);
  assert.doesNotMatch(app, /Last session \$\{durShort/);
  assert.ok(app.includes('<div class="fr pfr" data-fh='));
  assert.ok(app.includes(' fp-phone" title='));
  assert.match(css, /\.about \.bio\{[^}]*border-left:2px solid var\(--or\)/);
  assert.match(app, /"", "about"\)/);
  assert.match(download, /Start playing/);
  assert.match(download, /don't run the installer/);
  assert.doesNotMatch(css, /\.f textarea,\.in,/);
  assert.match(css, /\.fr\{display:grid;grid-template-columns:30px 1fr auto/);
});

test('Option D surfaces stay charcoal and link blue stays off chrome', () => {
  assert.match(css, /--bg:#101114/);
  assert.match(css, /--bg2:#15171b/);
  assert.match(css, /--panel:#1b1d22/);
  assert.match(css, /--elev:#22252a/);
  assert.match(css, /--ln:#8BB4D8/);
  assert.match(css, /background:#0e0f12/);
  for (const navy of ["#24384f", "#1c2836", "#8ea2b8", "#0c121a", "#141b24", "#2a3a4d", "#1b2531", "#3b82f6", "#151c24"]) {
    assert.equal(css.toLowerCase().includes(navy), false, navy);
  }
  assert.doesNotMatch(css, /input[^{]*\{[^}]*border-color:#8BB4D8/);
  assert.doesNotMatch(css, /rgba\(139,180,216/);
});
