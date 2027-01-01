'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const app = fs.readFileSync(path.join(root, 'static', 'assets', 'app.js'), 'utf8');
const css = fs.readFileSync(path.join(root, 'static', 'assets', 'option-d.css'), 'utf8');
const layout = fs.readFileSync(path.join(root, 'layout.html'), 'utf8');

test('signed-in weekly dashboard reads days, total, range and delta from /home/week', () => {
  assert.match(app, /const weekReady = !!\(wk && Array\.isArray\(wk\.days\) && wk\.days\.length\)/);
  assert.match(app, /const days = weekReady \? wk\.days/);
  assert.match(app, /const weekTenths = weekReady && wk\.tenths != null \? wk\.tenths/);
  assert.match(app, /const range = \(weekReady && wk\.label\)/);
  assert.match(app, /weekTenths !== wk\.prev_tenths/);
  assert.match(app, /mpWeek = \(\(wk && wk\.games\) \|\| \[\]\)/);
  assert.doesNotMatch(app, /const weekTenths = profileDays && mineP\.overall\.tenths_7d/);
});

test('desktop app pill uses the device session and live presence, not lifetime hours', () => {
  assert.match(app, /const deviceOn = !!deviceSession/);
  assert.match(app, /const tracking = clientState === "tracking"/);
  assert.match(app, /tracking \? "Tracking" : connected \? "Connected" : "Not connected"/);
  assert.doesNotMatch(app, /deviceOn \|\| tracking/);
  assert.match(app, /const hideOb = played \|\| deviceOn \|\| localStorage\.getItem\(OB_HIDE\) === "1"/);
});

test('home and profile preload icons for every displayed game list', () => {
  assert.match(app, /loading="eager"/);
  assert.match(app, /h\.most_played \|\| \[\]\)\.map\(g => g\.game_id\), f && f\.top_games/);
  assert.match(app, /recentP && recentP\.games \? recentP\.games\.map\(g => g\.game_id\)/);
  assert.match(app, /mineP && mineP\.recent \? mineP\.recent\.map\(r => r\.game_id\)/);
  assert.match(app, /\(p\.recent \|\| \[\]\)\.map\(r => r\.game_id\)/);
  assert.match(app, /iconCache\[g\.game_id\] = g\.icon_path/);
});

test('signed-out nav and #1 game card metadata match the locked labels', () => {
  assert.match(layout, />Sign in</);
  assert.match(layout, />Get Fraglink</);
  assert.match(app, />Sign in</);
  assert.match(app, />Get Fraglink</);
  assert.match(app, /function gameMetaHtml/);
  assert.match(app, /\["Genre", g && genreLabel\(g\.genre \|\| g\.genres\)\]/);
  assert.match(app, /\["Developer", g && g\.developer\]/);
  assert.match(app, /\["Released", g && releaseYear\(g\.release_date\)\]/);
  assert.match(css, /\.yw a\.av\.init\{display:flex;align-items:center;justify-content:center\}/);
});
