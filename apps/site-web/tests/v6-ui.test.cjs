'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages', 'index.html'), 'utf8');
const build = fs.readFileSync(path.join(root, 'build.py'), 'utf8');

test('navbar logo is 28px and the BETA badge sits inline beside the wordmark', () => {
  assert.match(layout, /width="132" height="28"/);
  assert.match(css, /\.logo img\{height:28px;width:auto\}/);
  assert.match(css, /\.logo \.beta\{position:static;transform:none;/);
  assert.doesNotMatch(css, /\.logo \.beta\{position:absolute/);
  const nav = layout.match(/<nav class="nav">[\s\S]*?<\/nav>/)[0];
  assert.doesNotMatch(nav, /Media/);
  assert.doesNotMatch(app, /\["media", "\/media", "Media"\]/);
});

test('official slogan is Time well played. on the landing hero and in metadata', () => {
  assert.match(home, /Time well played\./);
  assert.match(home, /class="slogan-line"/);
  assert.match(build, /Time well played\./);
  assert.doesNotMatch(home, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(app, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(css, /PLAY\. CONNECT\. TRACK\./);
});

test('signed-in home, new-user empty state and profile milestones use live labels', () => {
  assert.match(app, /panel\("Your week"/);
  assert.match(app, /Hours per day/);
  assert.match(app, /Most played this week/);
  assert.match(app, /Welcome to Fraglink,/);
  assert.match(app, /Import from Steam/);
  assert.match(app, /Link Battle\.net/);
  assert.match(app, /Add your Gaming Rig/);
  assert.match(app, /sec\("Milestones"/);
  assert.match(app, /Member since/);
  assert.match(app, /Played this week/);
  assert.doesNotMatch(app, /FIRST TIME/);
  assert.doesNotMatch(app, /xfire/i);
});

test('gaming preferences editor, profile layout and mockup copy are wired', () => {
  assert.match(app, /Gaming preferences/);
  assert.match(app, /favorite_genres/);
  assert.match(app, /usually_on/);
  assert.match(app, /voice_chat/);
  assert.match(app, /gaming_region/);
  assert.match(app, /settings#gaming-preferences/);
  assert.match(app, /Add your gaming preferences in Settings/);
  assert.match(app, /class="details-grid"/);
  assert.match(app, /<h3>About me<\/h3>/);
  assert.match(app, /Media &amp; signatures »/);
  assert.match(app, /More profiles »/);
  assert.match(app, /Hover a day for details/);
  assert.match(app, /This week · /);
  assert.match(app, /In game/);
  assert.match(app, /cleanSummary/);
  assert.match(css, /\.nu \.card b\{[^}]*font-size:13px/);
  assert.match(css, /\.nu \.card \.btn\{flex-shrink:0\}/);
  assert.doesNotMatch(app, /for the first time/);
  assert.doesNotMatch(app, /See more/);
  assert.match(css, /\.gtb \.btn\.sm\.on/);
  assert.match(css, /\.land-two\{display:grid;grid-template-columns:1fr 1fr/);
  assert.match(css, /\.rig dt\{color:#8395a8\}/);
  assert.match(css, /\.ms-tile\{[^}]*border:1px solid #c9a227/);
  assert.match(css, /\.home42 \.feat\.land h1\{font-size:21px/);
});

test('news summaries drop a raw URL and the preposition immediately before it', () => {
  const start = app.indexOf('const cleanSummary = ');
  assert.ok(start >= 0, 'cleanSummary is defined');
  const line = app.slice(start, app.indexOf('\n', start));
  const cleanSummary = eval(line.replace('const cleanSummary = ', '').replace(/;$/, ''));
  assert.equal(
    cleanSummary('The Fraglink /played addon is on CurseForge at https://www.curseforge.com/projects/1766775 so you can import exact World of Warcraft hours.'),
    'The Fraglink /played addon is on CurseForge so you can import exact World of Warcraft hours.'
  );
  assert.equal(cleanSummary('Available from https://example.com/dl now.'), 'Available now.');
  assert.equal(cleanSummary('Posted via https://example.com/x yesterday.'), 'Posted yesterday.');
});
