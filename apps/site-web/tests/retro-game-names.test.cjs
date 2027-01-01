const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const read = f => fs.readFileSync(path.join(__dirname, "..", "static", "assets", f), "utf8");

test("retro boxes show game names in the live white, not link blue", () => {
  const css = read("retro.css");
  const blue = css.indexOf(".pv3 a,.pv3 .gl,.pv3 a:hover");
  const white = css.indexOf("a.glink,.pv3 a.glink,.fr .gm.ingame");
  assert.ok(blue > 0 && white > blue, "the white rule must follow the blue .pv3 link rule");
  assert.match(css.slice(white), /^[^{]*\.flist \.gm-st:not\(\.listen\),\.pgr \.nm\{color:var\(--tx\)\}/);
  assert.match(css.slice(white), /\.pv3 a\.glink:hover[^{]*\{color:#fff;text-decoration:underline\}/);
  assert.match(read("app.js"), /<div class="gm ingame">\$\{iconLink\(p\.game_id/);
});
