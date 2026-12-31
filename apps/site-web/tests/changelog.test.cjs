const { readFileSync } = require('node:fs');
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');

const app = readFileSync(__dirname + '/../static/assets/app.js', 'utf8');
const page = readFileSync(__dirname + '/../pages/changelog.html', 'utf8');

const block = app.slice(app.indexOf('const CL_PARTS ='), app.indexOf('/* ---------- /connect/wow'));

function element() {
  return { dataset: {}, hidden: false, textContent: '', innerHTML: '', addEventListener() {}, scrollIntoView() {}, setAttribute() {}, classList: { toggle() {} } };
}

/* Runs pages.changelog against a tiny fake page. */
async function render(changelog) {
  const sections = [];
  const note = element(), empty = element(), pager = element();
  pager.before = s => sections.push(s);
  pager.links = [];
  pager.appendChild = a => pager.links.push(a);
  note.textContent = 'No changelog entries yet.';
  const context = {
    pages: {}, changelog,
    esc: s => String(s).replaceAll('<', '&lt;'), htab: s => s,
    document: { createElement: () => { const s = element(); s.addEventListener = (_, fn) => { s.click = fn; }; s.remove = () => sections.splice(sections.indexOf(s), 1); return s; } },
    $: (q, root) => root === empty ? note : q === '.cl-pager' ? pager : q === '.cl-empty' ? empty : element(),
    htab: s => s,
    $$: s => s === '.cl-tabs button' ? [] : [...sections],
  };
  vm.runInNewContext(block, context);
  await context.pages.changelog();
  return { sections, note, empty, pager };
}

const entry = over => ({ area: 'Website', date: '2026-12-30', label: '30 December 2026', new: [], changes: [], fixes: [], ...over });

test('headings are Features, Improvements and Fixes, and empty ones are hidden', async () => {
  const { sections, empty } = await render(async () => ({ entries: [entry({ new: ['A'], new_html: '<ul><li>A</li></ul>', changes_html: '', fixes: ['B'] })] }));
  const html = sections[0].innerHTML;
  assert.ok(html.includes('<h4>Features</h4>'));
  assert.ok(html.includes('<h4>Fixes</h4>'));
  assert.ok(!html.includes('Improvements'));
  assert.ok(!/<h4[^>]*>(<span>)?(New|Changes)(<\/span>)?<\/h4>/.test(html));
  assert.equal(empty.hidden, true);
});

test('an empty list shows the empty state', async () => {
  const none = await render(async () => ({ entries: [] }));
  assert.equal(none.empty.hidden, false);
  assert.equal(none.note.textContent, 'No changelog entries yet.');
});

test('monthly cards keep the area tag, and paging works', async () => {
  for (const f of ['All', 'App', 'Website']) assert.ok(page.includes(`data-f="${f}"`), f);
  const entries = Array.from({ length: 9 }, (_, i) => entry({ area: i % 2 ? 'App' : 'Website', new: ['A'], changes: ['B'], fixes: ['C'], changes_html: '<ul><li>B</li></ul>' }));
  const { sections, pager, empty } = await render(async () => ({ entries }));
  assert.equal(sections.length, 9);
  assert.equal(empty.hidden, true);
  for (const s of sections) {
    assert.match(s.innerHTML, /^<h2><span class="cl-tag (App|Website)">(App|Website)<\/span>December 2026<\/h2>/);
    assert.match(s.innerHTML, /<h4>Improvements<\/h4>/);
  }
  assert.deepEqual(sections.map(s => s.hidden), [...Array(8).fill(false), true]);
  assert.equal(pager.links.length, 2);
  pager.links[1].click({ preventDefault() {} });
  assert.deepEqual(sections.map(s => s.hidden), [...Array(8).fill(true), false]);
});

test('a failed request shows a neutral message, never old entries', async () => {
  const { sections, note, empty } = await render(async () => { throw new Error('changelog 500'); });
  assert.equal(sections.length, 0);
  assert.equal(empty.hidden, false);
  assert.equal(note.textContent, "The changelog couldn't be loaded. Please try again in a few minutes.");
  assert.ok(app.includes('if (!r.ok) throw new Error("changelog " + r.status)'));
});

test('private notes survive editing unchanged, and unlabelled lines stay private', () => {
  const admin = readFileSync(__dirname + '/../static/assets/admin.js', 'utf8');
  const src = admin.slice(admin.indexOf('const CL_PRIVATE ='), admin.indexOf('async function changelog('));
  const { clPrivate, clPrivateText } = vm.runInNewContext(src + '; ({ clPrivate, clPrivateText })');
  const notes = clPrivate('- security: One\n\nfeature: Two\nThree');
  assert.equal(clPrivateText(notes), 'security: One\nuncategorised: feature: Two\nuncategorised: Three');
  assert.equal(clPrivateText(clPrivate(clPrivateText(notes))), clPrivateText(notes));
});

test('shipped changelog.html carries no history, only the empty state', () => {
  assert.equal(page.includes('data-k='), false);
  assert.equal(page.includes('<li>'), false);
  assert.match(page, /class="panel cl-empty"/);
  assert.match(page, /No changelog entries yet\./);
});
