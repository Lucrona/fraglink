const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = (...p) => fs.readFileSync(path.join(__dirname, "..", ...p), "utf8");
const app = read("static", "assets", "app.js");
const desktop = (f) => fs.readFileSync(path.join(__dirname, "..", "..", "desktop", "ui", f), "utf8");
const TIP = "Fraglink has verified this game's details and confirmed that playtime tracking works.";

test("profile games table keeps a Past 7 days column and filter", () => {
  assert.match(app, /\["week", "Past 7 days", "n"\]/);
  assert.match(app, /data-gf="week">Past 7 days</);
});

test("verified tick: same wording on the site and in the app", () => {
  assert.ok(app.includes(TIP.replace("'", "&#39;")));
  assert.match(app, /\$\{d\.verified \? VTICK : ""\}/);
  assert.ok(desktop("options.js").includes(TIP.replace("'", "&#39;")));
  assert.ok(!desktop("options.js").includes("Verified by Fraglink"));
});

test("18+ switches exist on the site and in the app, off by default", () => {
  for (const name of ["show_adult_games", "show_adult_publicly"]) {
    assert.ok(app.includes(`name="${name}" \${u.${name} && !u.is_minor ? "checked" : ""}`), name);
    assert.ok(desktop("options.html").includes(`data-pv-top="${name}"`), name);
    assert.ok(desktop("options.js").includes(`${name}: a.${name} === true`), name);
  }
});
