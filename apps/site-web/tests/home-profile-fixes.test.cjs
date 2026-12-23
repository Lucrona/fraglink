'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');

test('signed-in Your week puts Online · Playing under the username and greys hrs this week', () => {
  assert.match(app, /class="wm-tx"/);
  assert.match(app, /yw-who[\s\S]*wm-tx[\s\S]*yw-st/);
  assert.match(css, /\.yw \.yw-hrs span\{[^}]*color:#dfe8f1/);
  assert.match(css, /\.yw \.yw-hrs\{[^}]*color:#f0a040/);
});

test('recent games shows 4 titles, wide thumbnails, and a collage for other games', () => {
  assert.match(app, /g\.slice\(0, 4\), rest = g\.slice\(4\)/);
  assert.match(app, /class="a collage n\$\{n\}"/);
  assert.doesNotMatch(app, /artGrad\("other"\)"><\/span><div class="w"><b>\$\{rest\.length\} other games/);
  assert.match(css, /\.home42 \.rg span\.a\{[^}]*width:96px;height:44px/);
  assert.match(css, /\.home42 \.rg span\.a\{[^}]*border:1px solid #202c3a/);
  assert.match(css, /\.home42 \.rg span\.a\.collage\.n4\{grid-template-columns:1fr 1fr/);
});

test('Friends online lists offline friends under an OFFLINE heading', () => {
  assert.match(app, /\/friends\/page\?limit=30/);
  assert.match(app, /fr-offh">OFFLINE/);
  assert.match(app, /Last seen Yesterday/);
  assert.match(app, /off\.slice\(0, 6\)/);
  assert.match(css, /\.home42 \.fr42 \.fr-offh\{[^}]*font-size:10\.5px/);
  assert.match(css, /\.home42 \.fr42 \.fr-offh\{[^}]*color:#7e8fa3/);
});

test('Friends activity groups multi-session rows and uses a live playing now marker', () => {
  assert.match(app, /across \$\{g\.parts\.length\} sessions/);
  assert.match(app, /\+ \$\{g\.parts\.length\} sessions/);
  assert.match(app, /class="pnow"><i class="sd playing"><\/i> playing now/);
  assert.match(app, /aria-expanded/);
  assert.match(css, /\.home42 \.gfeed \.cnt\{[^}]*color:#f0b429/);
  assert.match(css, /\.home42 \.gfeed \.pnow\{[^}]*border:0/);
});

test('profile hero uses the compact playing badge and platform icons below it', () => {
  assert.match(app, /class="playing-badge"/);
  assert.match(app, /<i class="sd playing"><\/i>/);
  assert.match(app, /\$\{np\}\$\{badges\}/);
  assert.doesNotMatch(app, /if \(live\) sub \+= ` · Playing/);
  assert.match(css, /\.playing-badge\{display:inline-flex;align-items:center;gap:7px/);
  assert.match(css, /\.playing-badge \.tm\{color:#b7d9b9/);
  assert.match(css, /\.playing-badge \.tm\{[^}]*white-space:nowrap/);
  assert.match(css, /\.pv3 a\.lb,.pv3 \.lbadges \.lb\{[^}]*color:#aab6c3/);
  assert.match(css, /\.pv3 a\.lb:hover,.pv3 a\.lb:focus-visible\{color:var\(--bc\)/);
  assert.match(css, /@media\(max-width:640px\)\{\s*\.ph \.inr\{flex-wrap:wrap/);
  assert.match(css, /\.ph \.av\{width:96px!important;height:96px!important\}/);
  assert.match(app, /bnet: \["Battle\.net", "#00aeff"/);
});

test('profile recent activity is capped with See more, and milestones use shield crests', () => {
  assert.match(app, /const ACT_CAP = 8/);
  assert.match(app, /data-actmore>See more/);
  assert.match(app, /Show less/);
  assert.match(app, /svg class="crest" viewBox="0 0 48 56"/);
  assert.match(app, /M4 3h40v28c0 11-9 19-20 23C13 50 4 42 4 31z/);
  assert.match(app, /it\.key === "joined"/);
  assert.match(app, /crestSvg\("silver", "clock"/);
  assert.match(app, /crestSvg\("orange", "grid"/);
  assert.match(app, /crestSvg\("gold", "cal"/);
  assert.match(app, /class="tic wow"/);
});
