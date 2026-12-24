'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const admin = fs.readFileSync(path.join(root, 'static/assets/admin.js'), 'utf8');
const app = fs.readFileSync(path.join(root, 'static/assets/app.js'), 'utf8');

test('Admin Site settings has a staff Website Release check', () => {
  assert.match(admin, /Website Release/);
  assert.match(admin, /Verify latest release/);
  assert.match(admin, /\/admin\/release-check/);
  assert.match(admin, /Up to date/);
  assert.match(admin, /Update available/);
});

test('the release check is not shown on the public site', () => {
  assert.doesNotMatch(app, /release-check/);
  assert.doesNotMatch(app, /Verify latest release/);
  assert.doesNotMatch(app, /Website Release/);
});
