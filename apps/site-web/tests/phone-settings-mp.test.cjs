const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = (...p) => fs.readFileSync(path.join(__dirname, "..", ...p), "utf8");
const app = read("static", "assets", "app.js");
const site = read("static", "assets", "site.css");
const css = read("static", "assets", "option-d.css");

test("All time game rows have no past 7 days line", () => {
  assert.doesNotMatch(app, /weekHours\(g\) \+ " · past 7 days"/);
  // one row template, used by the first paint and the All time / Past 7 days toggle
  assert.match(app, /<span class="mp-sub"[^>]*>\$\{mpSub\(\{ \.\.\.g, last_played_at: at \}, week\)\}<\/span>/);
  assert.match(app, /topGames\.map\(\(g, i\) => mpRow\(g, i, false\)\)/);
  assert.match(app, /rows\.map\(\(g, i\) => mpRow\(g, i, week, mx\)\)/);
});

test("game rows without a last played date show no dash", () => {
  const src = app.match(/^function mpSub\(g, week\) \{[\s\S]*?^\}/m)[0];
  const mpSub = new Function("totalLabel", "lastPlayed", `${src}; return mpSub;`)(m => `${m / 60} h`, () => "Mon");
  const dated = { total_min: 120, last_played_at: "2026-12-28T10:00:00Z" };
  assert.strictEqual(mpSub(dated, false), "Mon");
  assert.strictEqual(mpSub(dated, true), "2 h total · Mon");
  for (const last_played_at of [null, undefined, ""]) {
    assert.strictEqual(mpSub({ total_min: 120, last_played_at }, false), "");
    assert.strictEqual(mpSub({ total_min: 120, last_played_at }, true), "2 h total");
  }
});

test("phones show the hours in the Past 7 days view", () => {
  assert.ok(css.includes('table.gt.mp-table[data-mp-mode="week"] tr.mp-row td.mp-week{display:block !important'));
});

test("phone settings column can shrink to the screen", () => {
  assert.ok(site.includes(".frm{grid-template-columns:minmax(0,1fr)}"));
  assert.ok(site.includes(".frm>*{min-width:0;overflow-wrap:anywhere}"));
  assert.ok(site.includes(".conn{grid-template-columns:40px minmax(0,1fr)}"));
});
