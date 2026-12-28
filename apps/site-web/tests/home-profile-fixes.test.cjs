'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');

test('signed-in home uses the rolling past-7-days window and presence line', () => {
  assert.match(app, /hrs · past 7 days/);
  assert.match(app, /presenceLine\(pres\)/);
  assert.match(app, /function presenceLine\(p, withDur\)/);
  assert.equal((app.match(/function presenceLine\(/g) || []).length, 1);
  assert.match(app, /\$\{spotifyIco\(\)\}<span class="st-txt">Listening to \$\{esc\(listen\)\}<\/span>/);
  assert.match(app, /presenceMark\(line, pres\)/);
  assert.doesNotMatch(app, /Listening to \$\{spotifyIco\(\)\}/);
  assert.doesNotMatch(app, /Online · Playing/);
  assert.match(css, /\.yw \.hrs/);
});

test('recent games and friends stay on the signed-in home', () => {
  assert.match(app, /Your recent games/);
  assert.match(app, /data-ff="all"/);
  assert.match(app, /data-ff="online"/);
  assert.match(app, /data-ff="game"/);
  assert.match(app, /Add friend/);
  assert.match(app, /Latest news/);
  assert.match(app, /Quick actions/);
});

test('profile friends, featured profile, and /friends show Spotify listening', () => {
  assert.match(app, /if \(listen\) \{ label = "Listening"; cls = "online"; title = "Listening to " \+ listen; \}/);
  assert.match(app, /function listenOf\(f\)/);
  assert.match(app, /function listenText/);
  assert.match(app, /Listening to /);
});

test('profile hero keeps friend actions, share, and privacy-aware hours', () => {
  assert.match(app, /presenceLine\(pres, true\)/);
  assert.match(app, /Edit profile/);
  assert.match(app, /data-share>Share/);
  assert.match(app, /data-add>Add friend/);
  assert.match(app, /Request sent/);
  assert.match(app, /data-accept>Accept/);
  assert.match(app, />Friends</);
  assert.match(app, /bnet: \["Battle\.net", "#00aeff"/);
  assert.match(app, /spotify: \["Spotify", "#1db954"/);
  assert.match(css, /\.pbanner/);
  assert.match(css, /\.stabs/);
});

test('profile recent activity is capped at 12 with See more, and milestones link out', () => {
  assert.match(app, /const ACT_CAP = 12/);
  assert.match(app, /data-actmore>See more →/);
  assert.doesNotMatch(app, /See more »/);
  assert.match(app, /Show less/);
  assert.match(app, /geoEmblem/);
  assert.match(app, /LOCKED · NEXT UP/);
  assert.match(app, /✓ EARNED/);
  assert.match(app, /hero-status/);
  assert.match(app, /\/milestones/);
  assert.match(app, /msPage/);
  assert.match(app, /« Back to profile/);
  assert.match(app, /Hours 11|\"Hours\", 11/);
  assert.match(app, /Save Spotify/);
  assert.match(app, /\/me\/spotify/);
  assert.match(app, /OCE \(GMT\+10\/\+11\)/);
  assert.match(app, /"OCE \(GMT\+10\/\+11\)", "NZ \(GMT\+12\/\+13\)"/);
  assert.match(app, /"NA West \(GMT-8\)", "NA Mountain \(GMT-7\)", "NA Central \(GMT-6\)"/);
  assert.match(app, /"EU East \(GMT\+2\)", "South Asia \(GMT\+5:30\)", "SEA \(GMT\+8\)"/);
});
