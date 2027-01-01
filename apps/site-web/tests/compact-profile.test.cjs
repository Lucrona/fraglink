// Past 7 days / Your week chart and the Miniprofile image stay compact.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');

const read = f => fs.readFileSync(path.join(__dirname, '..', 'static', 'assets', f), 'utf8');
const app = read('app.js');
const barsHtml = new Function(`${app.match(/function barsHtml\(days, maxH\) \{[\s\S]*?\n\}/)[0]}; return barsHtml;`)();
const heights = html => [...html.matchAll(/height:(\d+)px/g)].map(m => +m[1]);
const values = html => [...html.matchAll(/class="v">([^<]*)</g)].map(m => m[1]);

test('both week charts use bars no taller than 48px', () => {
  assert.equal((app.match(/<div class="bars">\$\{barsHtml\(days, 48\)\}/g) || []).length, 2);
});

test('zero days keep a baseline and a 0 label; an all-zero week has no labels', () => {
  const week = barsHtml([{ tenths: 235 }, { tenths: 0 }, { tenths: 1 }], 48);
  assert.deepEqual(heights(week), [48, 2, 2]);
  assert.deepEqual(values(week), ['23.5', '0', '0.1']);
  const none = barsHtml([{ tenths: 0 }, { tenths: 0 }], 48);
  assert.deepEqual(heights(none), [2, 2]);
  assert.deepEqual(values(none), ['', '']);
});

test('chart strip is 66px with slim centred bars, on every width', () => {
  const css = read('option-d.css');
  assert.match(css, /\.weekbars \.bars,\.weekbars \.bars \.d,\.yw \.bars,\.yw \.bars \.d\{height:66px\}/);
  assert.match(css, /\.weekbars \.bars \.b,\.yw \.bars \.b\{width:100%;max-width:40px;align-self:center/);
  for (const f of ['site.css', 'option-d.css'])
    assert.doesNotMatch(read(f), /(\.weekbars|\.yw) \.bars[^{]*\{height:(?!66px)/, f);
});

test('Miniprofile image is never wider than its own 460px', () => {
  for (const f of ['site.css', 'retro.css']) {
    const css = read(f);
    assert.match(css, /\.mp \.sigprev \.sigimg\{box-sizing:content-box;width:460px;max-width:calc\(100% - 2px\);height:auto/, f);
    assert.doesNotMatch(css, /575px/, f);
  }
});
