const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const read = f => fs.readFileSync(path.join(__dirname, "..", f), "utf8");
const app = read("static/assets/app.js");
const retro = read("static/assets/retro.css");
const live = read("static/assets/site.css");

test("the desktop header keeps the player search down to the phone layout", () => {
  assert.doesNotMatch(retro, /\.top \.search\{display:none\}/);
  assert.match(retro, /@media \(max-width:800px\)\{\.top \.right \.search\{width:120px\}\}/);
});

test("the signed-in desktop header can shrink instead of widening the page", () => {
  for (const rule of [".top .right{min-width:0}", ".top .right .find{flex:0 1 auto;min-width:100px}",
    ".top .right .who-menu{display:flex;justify-content:flex-end;flex:0 1000 auto;min-width:102px}",
    ".top .right .userpill>:not([title]){flex:none}",
    "@media (max-width:830px){.top .wrap:has(.find) .nav a{padding:0 4px}"]) assert.ok(retro.includes(rule), rule);
});

test("desktop Connections puts the buttons on the right, as live", () => {
  for (const rule of [".conn{display:grid;grid-template-columns:40px minmax(0,1fr) auto;",
    ".conn-actions{display:flex;gap:8px;justify-content:flex-end;flex-wrap:wrap}"]) {
    assert.ok(live.includes(rule), "live " + rule);
    assert.ok(retro.includes(rule), "retro " + rule);
  }
  assert.ok(retro.includes(".conn .btn{margin-left:0}"));
});

test("desktop text fields have the live focus ring", () => {
  const ring = ".f input:focus,.f select:focus,.search:focus,input.in:focus,input.t:focus{outline:none;border-color:rgba(255,255,255,.28);box-shadow:0 0 0 2px rgba(255,148,24,.28)}";
  assert.ok(live.includes(ring));
  assert.ok(retro.includes(ring));
  // after the header search's own border colour, so focus wins
  assert.ok(retro.indexOf(ring) > retro.indexOf(".top .search{background-color:var(--pn)"));
});

test("only the rig form sends the rig, so other saves can't overwrite newer rig edits", async () => {
  const start = app.indexOf('else if (k === "about" || k === "rig" || k === "gprefs") {');
  const block = app.slice(app.indexOf("{", start) + 1, app.indexOf('else if (k === "tz")', start)).trim().replace(/\}$/, "");
  const AsyncFunction = (async () => {}).constructor;
  const save = new AsyncFunction("k", "u", "v", "api", "ok", "f", "RIG_FIELDS", block);
  for (const form of ["about", "gprefs", "rig"]) {
    let body;
    await save(form, { rig: { cpu: "stale" } }, () => "x", async (_, o) => { body = o.body; return {}; }, () => {}, null, [["cpu"], ["gpu"]]);
    if (form === "rig") assert.deepEqual(body.rig, { cpu: "x", gpu: "x" });
    else assert.ok(!("rig" in body), form);
  }
});

test("crossing the phone breakpoint keeps the roster the visitor picked", () => {
  const between = (a, b) => app.slice(app.indexOf(a), app.indexOf(b, app.indexOf(a)));
  const src = between("const currentWowFlav = ", "const refreshVisibleWow = ") +
    between("let overviewWasMobile = ", "if (root._overviewResize)");
  const run = new Function("root", "$", "$$", "wowOpen", "pane", "overviewMobile", "drawLower", "refreshVisibleWow",
    src + "return onOverviewResize;");
  let mobile = false, buttons = [], shown;
  const draw = () => { // a redraw presses the default roster, Forever
    buttons = ["wow", "wow_forever"].map(f => ({ dataset: { wflav: f }, pressed: String(f === "wow_forever"),
      setAttribute(_, v) { this.pressed = v; } }));
  };
  const pressed = () => buttons.find(b => b.pressed === "true");
  const resize = run({ isConnected: true }, q => q === "[data-lower]" ? {} : pressed(), () => buttons,
    "wow_forever", "overview", () => mobile, draw, () => { shown = pressed().dataset.wflav; });
  draw();
  buttons[0].pressed = "true";
  buttons[1].pressed = "false";
  for (const width of [true, false]) { // to phone, then back to desktop
    mobile = width;
    resize();
    assert.equal(shown, "wow");
    assert.deepEqual(buttons.map(b => b.pressed), ["true", "false"]);
  }
});

test("resizing redraws only Overview, with caps taken at the new width", () => {
  assert.match(app, /if \(pane !== "overview" \|\| !root\.isConnected/);
  const lower = app.slice(app.indexOf("const liveLower = "), app.indexOf("root.innerHTML = `<div class=\"profile\">`"));
  for (const card of ["mostPlayedCard()", "miniCard()", "friendsCard()"]) assert.ok(lower.includes("${" + card + "}"), card);
});
