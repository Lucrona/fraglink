const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = f => fs.readFileSync(path.join(__dirname, "..", f), "utf8");
const css = read("static/assets/site.css");
const layout = read("layout.html");
const app = read("static/assets/app.js");

test("the live fonts are declared and used site-wide", () => {
  for (const family of ["Space Grotesk", "Fraglink Sans", "Fraglink Mono"])
    assert.ok(css.includes(`@font-face{font-family:"${family}"`), family);
  assert.match(css, /--head:"Space Grotesk",sans-serif;/);
  assert.match(css, /--font:"Fraglink Sans",sans-serif;/);
  assert.match(css, /--mono:"Fraglink Mono",monospace;/);
});

test("the colour tokens match the live theme", () => {
  for (const token of ["--bg:#101114", "--bg2:#15171b", "--panel:#1b1d22", "--elev:#22252a", "--top:#0e0f12",
    "--bar:#181a1e", "--or:#FF9418", "--on-or:#16110A", "--tx:#F1F0ED", "--mu:#B3B5B8", "--mu2:#9A9CA0",
    "--ln:#8BB4D8", "--sp:#1ED760", "--gold:#E0B44A", "--online:#3FBF5A", "--away:#D6B36A", "--bad:#d0605a"])
    assert.ok(css.includes(token), token);
});

test("the header shows the live logo with no beta stamp", () => {
  assert.match(layout, /<img src="\/assets\/logo\.svg" alt="Fraglink" width="160" height="28">/);
  assert.doesNotMatch(layout, /class="beta"/);
});

test("the signed-in username box matches the live menu", () => {
  const header = app.slice(app.indexOf("function renderHeader"), app.indexOf("async function logout"));
  assert.match(header, /class="userpill"/);
  assert.match(header, />Profile<\/a><a href="\/friends">Friends<\/a><a href="\/settings">Settings<\/a><a href="\/faq">FAQ<\/a>/);
  assert.match(header, /<button type="button" data-logout>Log out<\/button>/);
  assert.match(header, /esc\(u\.display_name \|\| u\.handle\)/);
});
