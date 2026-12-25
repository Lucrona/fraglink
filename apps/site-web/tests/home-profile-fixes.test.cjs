'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..', 'static', 'assets');
const css = fs.readFileSync(path.join(root, 'site.css'), 'utf8');
const app = fs.readFileSync(path.join(root, 'app.js'), 'utf8');

test('signed-in Your week puts Playing under the username and greys hrs this week', () => {
  assert.match(app, /class="wm-tx"/);
  assert.match(app, /yw-who[\s\S]*wm-tx[\s\S]*yw-st/);
  assert.match(app, /presenceLine\(pres\)/);
  assert.match(app, /function presenceLine\(p, withDur\)/);
  assert.equal((app.match(/function presenceLine\(/g) || []).length, 1);
  assert.match(app, /\$\{spotifyIco\(\)\}<span class="st-txt">Listening to \$\{esc\(listen\)\}<\/span>/);
  assert.match(app, /presenceMark\(line, pres\)/);
  assert.doesNotMatch(app, /Listening to \$\{spotifyIco\(\)\}/);
  assert.doesNotMatch(app, /Online · Playing/);
  assert.match(css, /\.yw \.yw-hrs span\{[^}]*color:#dfe8f1/);
  assert.match(css, /\.yw \.yw-hrs\{[^}]*color:#f0a040/);
  assert.match(css, /\.yw \.yw-st \.status\{[^}]*white-space:nowrap/);
  assert.match(css, /\.yw \.yw-st \.st-txt\{[^}]*text-overflow:ellipsis/);
  assert.match(css, /\.yw \.yw-st \.sp-ico\{[^}]*width:14px/);
  assert.match(css, /\.ph \.sub\{[^}]*font-size:13px/);
  assert.match(css, /\.yw \.yw-bg:after\{/);
});

test('recent games shows 4 titles, wide thumbnails, and a collage for other games', () => {
  assert.match(app, /g\.slice\(0, 4\), rest = g\.slice\(4\)/);
  assert.match(app, /class="a collage n\$\{n\}"/);
  assert.doesNotMatch(app, /artGrad\("other"\)"><\/span><div class="w"><b>\$\{rest\.length\} other games/);
  assert.match(css, /\.home42 \.rg span\.a\{[^}]*width:96px;height:44px/);
  assert.match(css, /\.home42 \.rg span\.a\{[^}]*border:1px solid #202c3a/);
  assert.match(css, /\.home42 \.rg span\.a\.collage\.n4\{grid-template-columns:1fr 1fr/);
});

test('Friends online is one continuous list without an OFFLINE heading', () => {
  assert.match(app, /\/friends\/page\?limit=30/);
  assert.match(app, /one continuous list, In-game → Online → Away → Offline/);
  assert.doesNotMatch(app, /fr-offh">OFFLINE/);
  assert.match(app, /Last seen Yesterday/);
  assert.match(app, /off\.slice\(0, 6\)/);
  assert.match(app, /listenText\(p\)/);
  assert.match(css, /\.home42 \.fr42 \.gm\.listen\{/);
});

test('Friends activity groups multi-session rows and uses a live playing now marker', () => {
  assert.match(app, /across \$\{g\.parts\.length\} sessions/);
  assert.match(app, /\+ \$\{g\.parts\.length\} sessions/);
  assert.match(app, /class="pnow"><i class="sd playing"><\/i> playing now/);
  assert.match(app, /aria-expanded/);
  assert.match(app, /panel\("Friends' activity"[\s\S]*View all »/);
  assert.equal((app.match(/Friends' activity[\s\S]{0,220}View all »/g) || []).length, 1);
  assert.match(css, /\.home42 \.gfeed \.cnt\{[^}]*color:#f0b429/);
  assert.match(css, /\.home42 \.gfeed \.pnow\{[^}]*border:0/);
});

test('profile friends, featured profile, and /friends show Spotify listening', () => {
  assert.match(app, /class="gm-st listen"/);
  assert.match(app, /listenChip\(listen, "status listen"\)/);
  assert.match(app, /function listenOf\(f\)/);
  assert.match(css, /\.flist \.gm-st\.listen\{color:#1db954\}/);
  assert.match(css, /\.featp \.fp-st \.status\.listen\{[^}]*color:#1db954/);
});

test('profile hero uses a flush Playing line and platform icons below it', () => {
  assert.match(app, /presenceLine\(pres, true\)/);
  assert.doesNotMatch(app, /class="playing-badge"/);
  assert.match(app, /\$\{badges\}<div class="acts">/);
  assert.match(css, /\.ph \.who,.ph h1,.ph \.sub,.ph \.lbadges,.ph \.acts\{margin-left:0;padding-left:0\}/);
  assert.match(css, /\.pv3 a\.lb,.pv3 \.lbadges \.lb\{[^}]*color:#aab6c3/);
  assert.match(css, /\.pv3 a\.lb:hover,.pv3 a\.lb:focus-visible\{color:var\(--bc\)/);
  assert.match(css, /@media\(max-width:640px\)\{\s*\.ph \.inr\{flex-wrap:wrap/);
  assert.match(css, /\.ph \.av\{width:96px!important;height:96px!important\}/);
  assert.match(app, /bnet: \["Battle\.net", "#00aeff"/);
  assert.match(app, /spotify: \["Spotify", "#1db954"/);
});

test('profile recent activity is capped at 12 with See more, and milestones link out', () => {
  assert.match(app, /const ACT_CAP = 12/);
  assert.match(app, /data-actmore>See more »/);
  assert.match(app, /Show less/);
  assert.match(app, /svg class="crest" viewBox="0 0 48 56"/);
  assert.match(app, /All milestones \(\$\{earned\} \/ \$\{total\}\) »/);
  assert.match(app, /See what's next »/);
  assert.match(app, /class="ms-sum"><div class="ms-sum-l">/);
  assert.match(app, /LOCKED · NEXT UP/);
  assert.match(app, /✓ EARNED/);
  assert.match(app, /hero-status/);
  assert.match(css, /\.ms-sum\{display:flex;align-items:flex-end;justify-content:space-between/);
  assert.match(css, /\.ph \.sub\.hero-status/);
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
