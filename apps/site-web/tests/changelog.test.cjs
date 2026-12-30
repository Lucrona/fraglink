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
    $$: () => [...sections],
  };
  vm.runInNewContext(block, context);
  await context.pages.changelog();
  return { sections, note, empty, pager };
}

const entry = over => ({ area: 'Website', date: '2026-12-30', label: '30 December 2026', new: [], changes: [], fixes: [], ...over });

test('headings are Features, Improvements and Fixes, and empty ones are hidden', async () => {
  const { sections, empty } = await render(async () => ({ entries: [entry({ new: ['A'], new_html: '<ul><li>A</li></ul>', changes_html: '', fixes: ['B'] })] }));
  const html = sections[0].innerHTML;
  assert.ok(html.includes('<h4 class="cl-h cl-features"><span>Features</span></h4>'));
  assert.ok(html.includes('<h4 class="cl-h cl-fixes"><span>Fixes</span></h4>'));
  assert.ok(!html.includes('Improvements'));
  assert.ok(!/<h4[^>]*>(<span>)?(New|Changes)(<\/span>)?<\/h4>/.test(html));
  assert.equal(empty.hidden, true);
});

test('an empty list shows the empty state', async () => {
  const none = await render(async () => ({ entries: [] }));
  assert.equal(none.empty.hidden, false);
  assert.equal(none.note.textContent, 'No changelog entries yet.');
});

test('monthly cards have no area tag or filter, and paging still works', async () => {
  assert.ok(!page.includes('cl-tabs'));
  assert.ok(!/data-f="(All|App|Website)"/.test(page));
  assert.ok(!block.includes('.cl-tabs'));
  const entries = Array.from({ length: 9 }, (_, i) => entry({ area: i % 2 ? 'App' : 'Website', new: ['A'], changes: ['B'], fixes: ['C'], changes_html: '<ul><li>B</li></ul>' }));
  const { sections, pager, empty } = await render(async () => ({ entries }));
  assert.equal(sections.length, 9);
  assert.equal(empty.hidden, true);
  for (const s of sections) {
    assert.match(s.innerHTML, /^<h2>December 2026<\/h2>/);
    assert.ok(!s.innerHTML.includes('cl-tag'));
    assert.match(s.innerHTML, /<h4 class="cl-h cl-improvements"><span>Improvements<\/span><\/h4>/);
  }
  assert.deepEqual(sections.map(s => s.hidden), [...Array(8).fill(false), true]);
  assert.equal(pager.links.length, 2);
  pager.links[1].click({ preventDefault() {} });
  assert.deepEqual(sections.map(s => s.hidden), [...Array(8).fill(true), false]);
});

test('changelog headings and cards use the agreed styles', () => {
  const css = readFileSync(__dirname + '/../static/assets/option-d.css', 'utf8');
  const site = readFileSync(__dirname + '/../static/assets/site.css', 'utf8');
  const header = css.match(/\.changelog section\[data-k\] > h2\{([^}]*)\}/)[1];
  for (const rule of ['background:#181A1E', 'height:52px', 'font-size:19px', 'font-weight:600']) assert.ok(header.split(';').includes(rule), rule);
  const section = css.match(/\.changelog \.body h4\.cl-h\{([^}]*)\}/)[1];
  for (const rule of ['font-size:17px', 'font-weight:600', 'color:#FAF9F7']) assert.ok(section.split(';').includes(rule), rule);
  assert.ok(css.includes('.changelog .body li::marker{color:#92969E}'));
  for (const [name, color] of [['features', '#FF9418'], ['improvements', '#8BB4D8'], ['fixes', '#80C9A8']])
    assert.ok(css.includes('.changelog .body h4.cl-' + name + '{--cl-accent:' + color + '}'));
  assert.ok(!css.includes('.cl-tabs') && !site.includes('.cl-tabs'));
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
