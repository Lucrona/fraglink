const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const read = p => fs.readFileSync(path.join(__dirname, "..", p), "utf8");
const app = read("static/assets/app.js");

test("game pages have no filler line under the title", () => {
  assert.doesNotMatch(app, /who's playing, info and news/);
});

test("wide profile shows the live Past 7 days chart after the Games table", () => {
  assert.match(app, /\$\{gamesPanel\}\$\{liveIn\(weekCard\)\}\$\{liveIn\(wowc\)\}/);
  assert.match(app, /const weekCard = p\.history_visible \? sec\("Past 7 days"/);
});

test("the wide-screen theme is built into desk.css and never loaded by phones", () => {
  assert.match(read("build.py"), /"desk-theme\.css"/);
  assert.doesNotMatch(read("layout.html"), /desk-theme/);
});

test("the Games pages keep their last panel off the footer", () => {
  // .games-page alone loses to option-d.css main.wrap{padding-bottom:0}
  assert.match(read("static/assets/desk-theme.css"), /^\.wrap\.games-page\{padding-bottom:20px\}/m);
  for (const f of ["pages/games.html", "pages/games-one.html"]) assert.match(read(f), /class="wrap [^"]*\bgames-page\b/);
});
