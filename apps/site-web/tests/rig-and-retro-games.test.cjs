const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const app = fs.readFileSync(path.join(__dirname, "..", "static/assets/app.js"), "utf8");
const server = fs.readFileSync(path.join(__dirname, "../../server/src/account.rs"), "utf8");

const fields = new Function("return " + app.match(/const RIG_FIELDS = (\[\[.*\]\]);/)[1])();

test("the rig form and both profile views use one ordered list", () => {
  assert.deepEqual(fields.map(f => f[0]), ["manufacturer", "cpu", "gpu", "memory", "storage", "motherboard", "monitor", "monitor2",
    "headset", "microphone", "keyboard", "mouse", "mousepad", "controller", "chair", "case", "os", "other"]);
  assert.equal(app.match(/RIG_FIELDS\.filter\(\(\[k\]\) => p\.rig\[k\]\)/g).length, 2);
  assert.doesNotMatch(app, /const RIG = /);
});

test("the server accepts exactly the website's rig fields", () => {
  const block = server.match(/pub const RIG_FIELDS: &\[&str\] = &\[([^\]]*)\];/)[1];
  assert.deepEqual([...block.matchAll(/"(\w+)"/g)].map(m => m[1]), fields.map(f => f[0]));
});

test("the profile shows ten Most played games and the Games tab pages by 15", () => {
  assert.match(app, /const GPAGE = 15;/);
  assert.match(app, /const RETRO_GPAGE = 10;/);
  assert.match(app, /const gamesPanel = liveIn\(mostPlayedCard\(\)\);/);
  assert.match(app, /topGames = \(p\.games \|\| \[\]\)\.slice\(0, 10\);/);
  assert.match(app, /gamesArgs = \[gamesBody\(GPAGE\)/);
  assert.match(app, /const per = retroView\(\) \? RETRO_GPAGE : GPAGE;/);
  assert.match(app, /limit: per, offset: st\.offset/);
  assert.match(app, /pagerHtml\(st\.offset, per, r\.total, st\.q\)/);
});
