'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8') + '\n' + fs.readFileSync(path.join(root, 'static', 'assets', 'option-d.css'), 'utf8');
const hero = fs.readFileSync(path.join(root, 'static', 'assets', 'hero.js'), 'utf8');

function helpers() {
  const src = [
    'const esc = s => String(s == null ? "" : s);',
    'const SPOTIFY_PATH = "M0 0";',
    'const spotifyIco = () => `<svg class="sp-ico"></svg>`;',
    'const isUnlisted = () => false;',
    'const icon = () => "";',
    'const playMins = () => "";',
    'const nf = { format: n => String(n) };',
    app.slice(app.indexOf('function listenText'), app.indexOf('function qs(')),
    app.slice(app.indexOf('const GENRE_SHORT'), app.indexOf('function platLabel')),
    app.slice(app.indexOf('function genreParts'), app.indexOf('function dayStamp')),
  ].join('\n');
  return vm.runInNewContext(src + '; ({ listenStatusHtml, presenceLine, genreMatches, genreParts, obKey, genreLabel })');
}

test('Spotify listening renderer keeps icon and green text on one line', () => {
  const { listenStatusHtml, presenceLine } = helpers();
  const html = listenStatusHtml('Nightcall — Kavinsky');
  assert.match(html, /class="listen-st"/);
  assert.match(html, /sp-ico/);
  assert.match(html, /Listening to Nightcall — Kavinsky/);
  const line = presenceLine({ status: 'online', listening_to: { track: 'Nightcall', artist: 'Kavinsky' } });
  assert.equal(line.kind, 'listen');
  assert.match(line.html, /listen-st/);
  const playing = presenceLine({ status: 'online', game_name: 'Hades', listening_to: { track: 'Nightcall', artist: 'Kavinsky' } });
  assert.equal(playing.kind, 'playing');
  assert.match(css, /#1ED760/);
  assert.match(css, /\.listen-st/);
});

test('per-account onboarding keys and single-genre matching', () => {
  const { genreMatches, obKey } = helpers();
  assert.equal(obKey({ handle: 'Lucrona' }), 'fl_ob_hide:Lucrona');
  assert.equal(genreMatches('Action · Racing', 'Action'), true);
  assert.equal(genreMatches('Action · RPG', 'Action'), true);
  assert.equal(genreMatches('Adventure', 'Action'), false);
  assert.match(app, /fl_ob_hide:/);
  assert.doesNotMatch(app, /localStorage\.(get|set)Item\("fl_ob_hide"/);
});

test('profile subpages, news-only latest, containers, and session hero persist', () => {
  assert.match(app, /PROFILE_SUBS = \["games", "activity", "friends", "media", "milestones", "wow"\]/);
  assert.match(app, /href="\/u\/\$\{encodeURIComponent\(p\.handle\)\}\/games"/);
  assert.match(app, /href="\/u\/\$\{encodeURIComponent\(p\.handle\)\}\/media"/);
  assert.match(app, /return newsItems\(h && h.news\)/);
  assert.doesNotMatch(app, /loadNewsBundle[\s\S]{0,200}\/changelog/);
  assert.match(css, /\.wrap-ed\{width:min\(960px/);
  assert.match(css, /\.wrap-read\{width:min\(820px/);
  assert.match(css, /\.wrap-auth/);
  assert.match(css, /\.milestone-summary__heading/);
  assert.match(css, /\.ms-card--earned/);
  assert.match(css, /\.download-troubleshooting/);
  assert.match(css, /\.faq-page/);
  assert.match(css, /calc\(50% - 620px\)/);
  assert.match(css, /\.wc > span/);
  assert.match(app, /wc-compact[\s\S]*?<div class="wc-meta">\$\{line\}<\/div>/);
  assert.match(hero, /sessionStorage/);
  assert.match(hero, /fraglink_hero_session/);
});
