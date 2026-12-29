'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const admin = fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', 'admin.js'), 'utf8');
const app = fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', 'app.js'), 'utf8');

test('moderators do not get the Games tab or artwork editor', () => {
  assert.match(admin, /\["games", "Games", can\.games/);
  assert.match(admin, /\["artwork", "Missing artwork", can\.games/);
  assert.match(admin, /if \(!can\.games\) \{ box\.innerHTML = ""; return; \}/);
});

test('profile milestones follow the achievements payload', () => {
  assert.match(app, /p\.milestones/);
  assert.match(app, /Show my achievements/);
  assert.match(app, /if \(!p\.milestones\)/);
  assert.match(app, /This player isn't sharing milestones/);
  assert.match(app, /\$\{p\.milestones \? `<a href="\/u\/\$\{encodeURIComponent\(p\.handle\)\}\/milestones"/);
  assert.match(app, /\$\{ms \? `<section class="card"><div class="ch"><h2>Milestones<\/h2>/);
});
