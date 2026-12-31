const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const css = fs.readFileSync(path.join(__dirname, "..", "static", "assets", "retro.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

test("desktop form labels keep one colour and weight on odd and even rows", () => {
  const painted = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter(([, sel, body]) => /\.frm\s*>\s*label/.test(sel) && /(^|;)\s*(color|font-weight|font)\s*:/.test(body))
    .map(([, sel, body]) => [sel.trim(), body]);
  assert.deepStrictEqual(painted, [[".frm>label", "color:var(--mu);text-align:right;font-weight:500"]]);
});
