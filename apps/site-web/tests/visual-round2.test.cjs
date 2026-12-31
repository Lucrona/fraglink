'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
/* the live layout: the retro blocks are covered by retro-live-theme.test.cjs */
const app = fs.readFileSync(path.join(root, 'static/assets/app.js'), 'utf8').replace(/\/\* retro:start \*\/[\s\S]*?\/\* retro:end \*\//g, "");
const css = fs.readFileSync(path.join(root, 'static/assets/site.css'), 'utf8') + '\n' + fs.readFileSync(path.join(root, 'static/assets/option-d.css'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages/index.html'), 'utf8');
const games = fs.readFileSync(path.join(root, 'pages/games.html'), 'utf8');

test('short genre labels collapse long catalogue names and duplicates', () => {
  const src = [
    'const nf = { format: n => String(n) };',
    app.slice(app.indexOf('const GENRE_SHORT'), app.indexOf('function platLabel')),
  ].join('\n');
  const { genreLabel, playtimeLabel } = vm.runInNewContext(src + '; ({ genreLabel, playtimeLabel })');
  assert.equal(genreLabel('Massively Multiplayer Online Role-Playing Game, Massively Multiplayer Online Game, Sandbox Game'), 'MMO · Sandbox');
  assert.equal(genreLabel('Survival Game, Action-Adventure Game, Sandbox Game'), 'Survival · Action');
  assert.equal(playtimeLabel(0), '0 h');
  assert.equal(playtimeLabel(0, 20), '<1 min');
  assert.equal(playtimeLabel(23), '23 min');
  assert.equal(playtimeLabel(84), '1.4 h');
});

test('round 2 profile, home, games and news listing rules are in the site', () => {
  assert.match(home, /Click to expand<\/span>/);
  assert.match(home, /<svg viewBox="0 0 16 16"/);
  assert.match(css, /\.appshot \.tb \.exp svg\{width:13px;height:13px/);
  assert.match(home, /data-dl-bottom/);
  assert.match(games, /data-ask-toggle/);
  assert.match(games, /id="request-game" hidden/);
  assert.match(games, /<span class="k">Genre<\/span>/);
  assert.match(games, /<span class="k">Sort<\/span>/);
  assert.match(app, /Share profile or get a signature/);
  assert.match(app, /pane === "media" \? miniprofile/);
  assert.doesNotMatch(app, /\$\{details\}\$\{gprefCard\}\$\{mini\}\$\{linkedCard\}/);
  assert.match(app, /Member since " \+ fullDate.format\(new Date\(p.member_since\)\) : "", p.friend_count/);
  assert.doesNotMatch(app, /conn-vt/);
  assert.match(app, /<span class="conn-ok">✓ Verified<\/span>/);
  assert.match(app, /<span class="conn-linked">Linked<\/span>/);
  assert.match(app, /stabs-wrap/);
  assert.match(css, /\.news\.news-one/);
  assert.match(css, /grid-template-columns:68px 1fr/);
  assert.match(css, /width:68px;height:68px/);
  assert.match(css, /\.wc \.pv/);
  assert.match(app, /<dt>Location<\/dt>/);
  assert.match(app, /data-pane="activity"[^>]*>\$\{actFull\}/);
  assert.match(app, /data-pane="friends"[^>]*>\$\{frFull\}/);
  assert.match(app, /friendBody\(p\.friends\.slice\(0, friendCap\(\)\)\)/);
  assert.match(app, /friendBody\(p\.friends\)/);
  assert.doesNotMatch(app, /data-pane="activity"[^>]*>\$\{mini\}/);
  assert.doesNotMatch(app, /data-pane="friends"[^>]*>\$\{fr\}/);
  assert.match(app, /rows\.slice\(0, wowPreviewCap\(\)\)/);
  assert.doesNotMatch(app, /data-wowcards[\s\S]{0,180}slice\(0, 6\)/);
  assert.match(app, /addEventListener\("resize", onOverviewResize\)/);
});
