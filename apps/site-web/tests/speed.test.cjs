const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const site = path.join(__dirname, "..");
const read = f => fs.readFileSync(path.join(site, f), "utf8");

test("every font file named in the stylesheet exists", () => {
  const files = [...read("static/assets/site.css").matchAll(/url\("\/(assets\/fonts\/[^"]+)"\)/g)].map(m => m[1]);
  assert.ok(files.length >= 8, "latin and rest of four faces");
  for (const f of files) assert.ok(fs.existsSync(path.join(site, "static", f)), f);
});

test("the profile page ships a skeleton and the script that picks its view", () => {
  assert.match(read("pages/u.html"), /__SKEL_PROFILE__[\s\S]*assets\/skel\.js\?v=\{\{v\}\}/);
  assert.match(read("build.py"), /"skel\.js"\)/);
});

test("the WebP news copy has its own address and falls back to the original", () => {
  const app = read("static/assets/app.js");
  const newsSrc = new Function("esc", app.match(/function newsSrc\(src\) \{[\s\S]*?\n\}/)[0] + "; return newsSrc;")(s => s);
  assert.equal(newsSrc("/api/v1/news-img/ab12.png"), 'src="/api/v1/news-img/ab12.png.webp" data-orig="/api/v1/news-img/ab12.png"');
  assert.equal(newsSrc("/api/v1/news-img/ab12.gif"), 'src="/api/v1/news-img/ab12.gif"');
  assert.equal(newsSrc("https://example.com/a.png"), 'src="https://example.com/a.png"');
  assert.match(app, /hasAttribute\("data-orig"\)/);
});

// A not-found, private or error message is much shorter than the skeleton it replaces. A footer
// that stays visible underneath would jump into view (CLS 0.9 on a phone).
test("the footer is hidden while either profile loading placeholder is up", () => {
  const css = read("static/assets/option-d.css");
  assert.match(css, /body:has\(#profile \[data-skel\],#profile \.sk-plain\) footer\{visibility:hidden\}/);
  // the two placeholders the rule names are the two the site draws
  assert.match(read("skeleton.py"), /<div class="profile skel" data-skel /);
  assert.match(read("static/assets/skel.js"), /class="empty wrap sk-plain"/);
  assert.match(read("pages/u.html"), /<div id="profile">\s*__SKEL_PROFILE__/);
});
