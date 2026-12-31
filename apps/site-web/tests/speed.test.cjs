const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const site = path.join(__dirname, "..");
const read = f => fs.readFileSync(path.join(site, f), "utf8");

test("every font file named in the stylesheet exists", () => {
  const files = [...read("static/assets/site.css").matchAll(/url\("\/(assets\/fonts\/[^"]+)"\)/g)].map(m => m[1]);
  for (const f of files) assert.ok(fs.existsSync(path.join(site, "static", f)), f);
});

test("every stylesheet and script the pages load is in the cache-busting hash", () => {
  const html = [read("layout.html"), ...fs.readdirSync(path.join(site, "pages")).map(f => read("pages/" + f))].join("\n");
  const hashed = read("build.py").match(/for f in \(([^)]*)\)/)[1];
  for (const [, file] of html.matchAll(/\/assets\/([\w.-]+\.(?:css|js))\?v=\{\{v\}\}/g)) assert.ok(hashed.includes(`"${file}"`), file);
  assert.doesNotMatch(html, /\/assets\/[\w.-]+\.(?:css|js)"/, "loaded without ?v=");
});

test("the WebP news copy has its own address and falls back to the original", () => {
  const app = read("static/assets/app.js");
  const newsSrc = new Function("esc", app.match(/function newsSrc\(src\) \{[\s\S]*?\n\}/)[0] + "; return newsSrc;")(s => s);
  assert.equal(newsSrc("/api/v1/news-img/ab12.png"), 'src="/api/v1/news-img/ab12.png.webp" data-orig="/api/v1/news-img/ab12.png"');
  assert.equal(newsSrc("/api/v1/news-img/ab12.gif"), 'src="/api/v1/news-img/ab12.gif"');
  assert.equal(newsSrc("https://example.com/a.png"), 'src="https://example.com/a.png"');
  assert.match(app, /hasAttribute\("data-orig"\)/);
});
