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
  // the profile panel and its links only exist when the server sent milestones
  assert.match(app, /const M = p\.milestones;\n  if \(M && Array\.isArray\(M\.items\) && M\.items\.length\) \{/);
  assert.equal((app.match(/\$\{encodeURIComponent\(p\.handle\)\}\/milestones`/g) || []).length, 1);
});
