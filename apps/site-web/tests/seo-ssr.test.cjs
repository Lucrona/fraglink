const { test, before } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');

const root = path.join(__dirname, '..');
const server = fs.readFileSync(path.join(root, '../server/src/ssr.rs'), 'utf8');
const marker = name => server.match(new RegExp(`${name}: &str =\\s*r?"([^"]*)"`))[1];
const OPEN = marker('BETA_OPEN');
const CLOSE = marker('BETA_CLOSE');
const STRIP = '<div class="preview-flag">';

// build into a copy, so tests running side by side never see a half-built dist/
let dist;
const read = f => fs.readFileSync(path.join(dist, f), 'utf8');
before(() => {
  const copy = fs.mkdtempSync(path.join(os.tmpdir(), 'fraglink-site-'));
  fs.cpSync(root, copy, { recursive: true, filter: s => !['dist', 'tests'].includes(path.basename(s)) });
  execFileSync('python3', [path.join(copy, 'build.py')], { stdio: 'pipe' });
  dist = path.join(copy, 'dist');
});

const htmlFiles = dir => fs.readdirSync(dir, { withFileTypes: true }).flatMap(e => {
  const p = path.join(dir, e.name);
  return e.isDirectory() ? htmlFiles(p) : p.endsWith('.html') ? [path.relative(dist, p)] : [];
});

test('the preview strip is inside the beta-host template, which the server knows', () => {
  for (const f of htmlFiles(dist)) {
    const page = read(f);
    const legal = f === 'privacy.html' || f === 'terms.html';
    assert.equal(page.split(STRIP).length - 1, legal ? 0 : 1, f);
    if (!legal) assert.ok(page.includes(`${OPEN}\n${STRIP}<div class="wrap">Private preview. Not public yet.</div></div>\n${CLOSE}`), f);
    // nothing else Caddy's templates would try to run
    assert.equal(page.split('{{').length - 1, legal ? 0 : 2, f);
  }
});

test('each server-rendered page has its insertion point exactly once', () => {
  for (const [file, anchor] of [['u.html', '<div id="profile">'], ['games.html', '<div data-list>'], ['games-one.html', 'data-game-root>']]) {
    assert.equal(read(file).split(anchor).length - 1, 1, file);
  }
});
