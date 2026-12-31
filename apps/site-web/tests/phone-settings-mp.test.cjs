const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const site = fs.readFileSync(path.join(__dirname, "..", "static", "assets", "site.css"), "utf8");

test("phone settings column can shrink to the screen", () => {
  assert.ok(site.includes(".frm{grid-template-columns:minmax(0,1fr)}"));
  assert.ok(site.includes(".frm>*{min-width:0;overflow-wrap:anywhere}"));
  assert.ok(site.includes(".conn{grid-template-columns:40px minmax(0,1fr)}"));
});
