'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', 'app.js'), 'utf8');

function renderer() {
  const now = Date.parse('2026-12-30T05:30:00Z');
  class FixedDate extends Date {
    static now() { return now; }
  }
  const start = app.indexOf('function listenText');
  const end = app.indexOf('function genreParts');
  assert.ok(start >= 0 && end > start);
  const src = [
    'const esc = s => String(s == null ? "" : s);',
    'const isUnlisted = g => !g || g === "unlisted";',
    'const icon = () => "";',
    'const gameHref = id => "/games/" + id;',
    'const spotifyIco = () => "";',
    app.slice(start, end),
    '({ presenceLine })',
  ].join('\n');
  const { presenceLine } = vm.runInNewContext(src, { Date: FixedDate });
  const ago = minutes => new FixedDate(now - minutes * 60000).toISOString();
  return { presenceLine, ago };
}

test('presence line shows how long a player has been in a game', () => {
  const { presenceLine, ago } = renderer();
  for (const [minutes, expected] of [[0, '1 min'], [12, '12 min'], [60, '1h'], [83, '1h 23m'], [125, '2h 5m']]) {
    const line = presenceLine({ status: 'online', game_id: 'hades', game_name: 'Hades', session_started_at: ago(minutes) }, true);
    assert.equal(line.kind, 'playing');
    assert.equal(line.title, `Playing Hades · ${expected}`);
    assert.ok(line.html.includes(`<span class="tm"> · ${expected}</span>`), line.html);
  }
});

test('presence line still renders without a session or an active game', () => {
  const { presenceLine, ago } = renderer();
  const noSession = presenceLine({ status: 'online', game_id: 'hades', game_name: 'Hades' }, true);
  assert.equal(noSession.title, 'Playing Hades');
  const hidden = presenceLine({ status: 'online', game_id: 'hades', game_name: 'Hades', session_started_at: ago(5) }, false);
  assert.equal(hidden.title, 'Playing Hades');
  assert.equal(presenceLine({ status: 'offline', game_id: 'hades', game_name: 'Hades', session_started_at: ago(5) }, true).title, 'Offline');
  assert.equal(presenceLine({ status: 'online' }, true).title, 'Online');
});
