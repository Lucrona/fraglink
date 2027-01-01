'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'site.css'), 'utf8');
/* the live layout: the retro blocks are covered by retro-live-theme.test.cjs */
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8').replace(/\/\* retro:start \*\/[\s\S]*?\/\* retro:end \*\//g, "");
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');
const home = fs.readFileSync(path.join(root, 'pages', 'index.html'), 'utf8');
const download = fs.readFileSync(path.join(root, 'pages', 'download.html'), 'utf8');
const faq = fs.readFileSync(path.join(root, 'pages', 'faq.html'), 'utf8');
const build = fs.readFileSync(path.join(root, 'build.py'), 'utf8');

test('Option D tokens, self-hosted fonts and corner-bracket nav are in place', () => {
  assert.match(css, /--bg:#101114/);
  assert.match(css, /--or:#FF9418/);
  assert.match(css, /Space Grotesk/);
  assert.match(css, /Fraglink Sans/);
  assert.match(css, /Fraglink Mono/);
  assert.match(css, /\.nav a\.on::before/);
  assert.match(layout, /width="160" height="28"/);
  const nav = layout.match(/<nav class="nav"[\s\S]*?<\/nav>/)[0];
  assert.doesNotMatch(nav, /Media/);
  assert.doesNotMatch(nav, /Players/);
});

test('official slogan is Time well played. on the landing hero', () => {
  assert.match(home, /<h1>Time well<br>played<span class="dot">\.<\/span><\/h1>/);
  assert.match(home, /played<span class="dot">/);
  assert.match(build, /Time well played\./);
  assert.doesNotMatch(home, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(app, /PLAY\. CONNECT\. TRACK\./);
  assert.doesNotMatch(css, /PLAY\. CONNECT\. TRACK\./);
});

test('signed-in home, new-user empty state and profile milestones use live labels', () => {
  assert.match(app, /Past 7 days/);
  assert.match(app, /Hours per day/);
  assert.match(app, /Install Fraglink and start playing/);
  assert.match(app, /Not connected/);
  assert.match(app, /optional/);
  assert.match(app, /Edit profile/);
  assert.match(app, /Member since/);
  assert.doesNotMatch(app, /FIRST TIME/);
  assert.doesNotMatch(app, /xfire/i);
  assert.doesNotMatch(app, /More profiles/);
});

test('download and FAQ copy avoid SmartScreen bypass instructions', () => {
  assert.match(download, /Designed to avoid interfering with games/);
  assert.match(download, /What Fraglink sends to its servers/);
  assert.match(download, /playfraglink.com or the official GitHub Releases/);
  assert.doesNotMatch(download, /More info/);
  assert.doesNotMatch(download, /Run anyway/);
  assert.doesNotMatch(download, /No anticheat risk/);
  assert.doesNotMatch(faq, /More info → Run anyway/);
  assert.doesNotMatch(faq, /More info → Run anyway/);
});

test('gaming preferences editor, profile layout and mockup copy are wired', () => {
  assert.match(app, /Gaming preferences/);
  assert.match(app, /favorite_genres/);
  assert.match(app, /usually_on/);
  assert.match(app, /voice_chat/);
  assert.match(app, /gaming_region/);
  assert.match(app, /id="gaming-preferences"/);
  assert.match(app, /Add your gaming preferences in Settings/);
  assert.match(app, /class="details-grid"/);
  assert.match(app, /class="gpref-grid"/);
  assert.match(app, /data-gchips/);
  assert.match(app, /\(Not set\)/);
  assert.match(app, /\(Use country\)/);
  assert.match(app, /If set to Use country, your profile Region falls back to your country\./);
  assert.match(app, /"MMO", "FPS", "Hero shooter"/);
  assert.match(app, /"Weeknights", "Weekends", "Evenings & weekends"/);
  assert.match(app, /"Discord", "In-game voice", "TeamSpeak"/);
  assert.match(app, /"OCE \(GMT\+10\/\+11\)", "NZ \(GMT\+12\/\+13\)", "NA West \(GMT-8\)", "NA Mountain \(GMT-7\)", "NA Central \(GMT-6\)"/);
  assert.match(app, /"UK \(GMT\)", "EU West \(GMT\+1\)", "EU East \(GMT\+2\)", "South Asia \(GMT\+5:30\)", "SEA \(GMT\+8\)"/);
  assert.match(app, /"SEA \(GMT\+8\)", "East Asia \(GMT\+9\)", "SA \(GMT-3\)", "MEA \(GMT\+3\/\+4\)"/);
  assert.doesNotMatch(app, /"OCE", "NA", "NA West"/);
  assert.match(app, /p\.about \? `<p class="bio">\$\{esc\(p\.about\)\}<\/p>`/);
  assert.match(app, /About " \+ esc\(nick\)/);
  assert.match(app, /overall\.days/);
  assert.doesNotMatch(app, /<h3>About me<\/h3>/);
  assert.match(app, /Media &amp; signatures »/);
  assert.match(app, /cleanSummary/);
  assert.doesNotMatch(app, /for the first time/);
  assert.match(app, /\/activity">See more →/);
  assert.doesNotMatch(app, /See more »/);
  assert.doesNotMatch(app, /gpref-edit/);
  assert.doesNotMatch(app, /settings#gaming-preferences/);
  assert.doesNotMatch(app, /placeholder="e\.g\. MMO, Hero shooter, Sim"/);
});

test('gaming preference helpers keep custom saved values', () => {
  const grab = (name) => {
    const start = app.indexOf(`const ${name} = `) >= 0 ? app.indexOf(`const ${name} = `) : app.indexOf(`function ${name}(`);
    assert.ok(start >= 0, name + ' is defined');
    if (app.startsWith('function ' + name, start) || app.slice(start).startsWith('function ' + name)) {
      let i = app.indexOf('{', start), depth = 0;
      for (; i < app.length; i++) { if (app[i] === '{') depth++; else if (app[i] === '}') { depth--; if (!depth) return app.slice(start, i + 1); } }
    }
    return app.slice(start, app.indexOf('\n', start));
  };
  const src = ['GENRES', 'GENRE_MAX', 'parseGenres', 'canonGenre', 'genreState', 'genreValue', 'prefSelect'].map(grab).join('\n');
  const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const helpers = eval(`(() => { ${src}; return { genreState, genreValue, prefSelect, GENRES }; })()`);
  const custom = helpers.genreState('MMO, Puzzle, sim');
  assert.deepEqual(custom.picked, ['MMO', 'Puzzle', 'Sim']);
  assert.deepEqual(custom.extras, ['Puzzle']);
  assert.equal(helpers.genreValue(custom.picked), 'MMO, Puzzle, Sim');
  const html = helpers.prefSelect('usually_on', 'Evenings', '(Not set)', ['Weeknights', 'Weekends']);
  assert.match(html, /<option value="Evenings" selected>Evenings<\/option>/);
  assert.match(html, /\(Not set\)/);
  const empty = helpers.prefSelect('gaming_region', '', '(Use country)', ['OCE', 'NA']);
  assert.match(empty, /<option value="" selected>\(Use country\)<\/option>/);
  assert.doesNotMatch(empty, /selected>OCE/);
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
