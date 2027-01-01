const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = f => fs.readFileSync(path.join(__dirname, "..", f), "utf8");
const css = read("static/assets/site.css");
const layout = read("layout.html");
const app = read("static/assets/app.js");
// The retro desktop stylesheet. Phones load the live site.css as it is.
const retro = read("static/assets/retro.css");

test("the live fonts are declared and used site-wide", () => {
  for (const family of ["Space Grotesk", "Fraglink Sans", "Fraglink Mono"])
    assert.ok(css.includes(`@font-face{font-family:"${family}"`), family);
  for (const sheet of [css, retro]) {
    assert.match(sheet, /--font:"Fraglink Sans",sans-serif;/);
    assert.match(sheet, /--mono:"Fraglink Mono",monospace;/);
  }
  assert.match(retro, /--head:"Space Grotesk",sans-serif;/);
  // no retro system fonts left
  assert.doesNotMatch(retro, /system-ui|-apple-system|Courier New/);
  // the desktop retro stylesheet declares the same font files
  for (const family of ["Space Grotesk", "Fraglink Sans", "Fraglink Mono"])
    assert.ok(retro.includes(`@font-face{font-family:"${family}"`), "retro " + family);
});

test("the colour tokens match the live theme", () => {
  for (const token of ["--bg:#101114", "--bg2:#15171b", "--panel:#1b1d22", "--elev:#22252a", "--top:#0e0f12",
    "--bar:#181a1e", "--or:#FF9418", "--on-or:#16110A", "--tx:#F1F0ED", "--mu:#B3B5B8", "--mu2:#9A9CA0",
    "--ln:#8BB4D8", "--sp:#1ED760", "--gold:#E0B44A", "--online:#3FBF5A", "--away:#D6B36A", "--bad:#d0605a"]) {
    if (!token.startsWith("--top:") && !token.startsWith("--bar:") && !token.startsWith("--on-or:"))
      assert.ok(css.includes(token), token);
    assert.ok(retro.includes(token), "retro " + token);
  }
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

test("there is no breadcrumb and one signed-out Home at every width", () => {
  assert.doesNotMatch(layout + app + read("pages/index.html"), /You are here|ycrumb|flCrumb|home-retro/);
  assert.doesNotMatch(read("static/assets/split.css"), /home-out/);
});

test("WoW characters and Milestones keep their live styling inside the retro profile", () => {
  assert.match(app, /const liveIn = html => html \? `<div class="live-in">/);
  assert.match(app, /\$\{liveIn\(wowc\)\}\$\{liveIn\(ach\)\}/);
  const scoper = read("css_scope.py");
  assert.match(scoper, /OUTSIDE = ":where\(:not\(\.retro \*\),\.live-in,\.live-in \*\)"/);
  assert.match(scoper, /INSIDE = ":where\(:not\(\.live-in,\.live-in \*\)\)"/);
});

test("the retro footer starts with the live footer logo", () => {
  const link = '<a class="fl" href="/" aria-label="Fraglink home"><img src="/assets/logo.svg" alt="Fraglink"></a>';
  const foot = layout.slice(layout.indexOf('<div class="retro r-foot">'));
  assert.ok(foot.includes(`<footer><div class="wrap">\n  ${link}\n`));
  assert.ok(retro.includes("footer .fl img{height:20px;width:auto}"));
});

test("the footer links are centred between the logo and the copyright", () => {
  const foot = layout.slice(layout.indexOf('<div class="retro r-foot">'));
  const nav = foot.match(/<nav class="fnav" aria-label="Footer">([\s\S]*?)<\/nav>\s*<span class="sp">/);
  assert.ok(nav, "links are grouped between the logo and the copyright");
  assert.deepEqual([...nav[1].matchAll(/>([^<]+)<\/a>/g)].map(m => m[1]),
    ["Download", "FAQ", "Games", "Changelog", "Status", "Media", "Privacy", "Terms", "Discord", "Contact"]);
  assert.ok(retro.includes("footer .wrap{display:grid;grid-template-columns:1fr auto 1fr;"));
  assert.ok(retro.includes("@media (max-width:879px){footer .wrap{grid-template-columns:1fr}"));
  assert.ok(read("static/assets/option-d.css").includes("footer .wrap{display:grid;grid-template-columns:repeat(3,auto);justify-content:center;"));
});
