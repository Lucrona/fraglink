'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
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
  assert.match(css, /brightness\(1\.35\)/);
  assert.match(css, /object-position:38% center/);
  assert.match(download, /hero-fraglink\.webp/);
  assert.doesNotMatch(home, /hero-art-static\.jpg/);
  assert.doesNotMatch(download, /hero-art-static\.jpg/);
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
  assert.match(css, /\.status \.dot/);
  assert.match(css, /#22C55E/);
  assert.match(css, /#F59E0B/);
  assert.match(css, /\.mss \.msbar/);
});
