const { readFileSync, readdirSync } = require('node:fs');
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vm = require('node:vm');

const ui = path.join(__dirname, '../../desktop/ui');
const read = f => readFileSync(path.join(ui, f), 'utf8');
const sources = readdirSync(ui).filter(f => /\.(js|html)$/.test(f));

// tauri-plugin-dialog replaces the browser dialogs with async ones: a direct call never blocks.
const BARE = /(?<![\w$.])(confirm|alert|prompt)\s*(\?\.)?\(/;
const GLOBAL = /\b(window|globalThis|self)\s*(\?\.|\.)\s*(confirm|alert|prompt)\s*(\?\.)?\(/;

test('no desktop UI file calls the browser confirm, alert or prompt', () => {
  const bad = [];
  for (const f of sources) {
    if (f === 'dialog.js') continue;
    read(f).split('\n').forEach((line, i) => { if (BARE.test(line) || GLOBAL.test(line)) bad.push(`${f}:${i + 1}`); });
  }
  assert.deepEqual(bad, []);
});

test('every shared confirm and prompt is awaited', () => {
  const bad = [];
  let calls = 0;
  for (const f of sources) {
    if (f === 'dialog.js') continue;
    const src = read(f);
    for (const m of src.matchAll(/FLDialog\s*(\?\.|\.)\s*(confirm|prompt)\b/g)) {
      calls++;
      if (!/\bawait\s+$/.test(src.slice(0, m.index))) bad.push(`${f}:${src.slice(0, m.index).split('\n').length}`);
    }
  }
  assert.deepEqual(bad, []);
  assert.ok(calls >= 8, `expected the known call sites, found ${calls}`);
});

test('both windows load the dialog module and styles before their script', () => {
  for (const [page, script] of [['index.html', 'app.js'], ['options.html', 'options.js']]) {
    const html = read(page);
    assert.ok(html.includes('href="dialog.css"'), page);
    assert.ok(html.indexOf('src="dialog.js"') > -1 && html.indexOf('src="dialog.js"') < html.indexOf(`src="${script}"`), page);
  }
});

test('signed out marks the status button offline', () => {
  assert.match(read('app.js'), /if \(btn\.disabled\) \{[^\n]*btn\.dataset\.st = 'offline';[^\n]*return; \}/);
});

/* A minimal DOM, just enough to drive dialog.js. */
function load() {
  let now = 0;
  const listeners = () => {
    const map = {};
    return {
      addEventListener: (t, fn) => { (map[t] ||= []).push(fn); },
      removeEventListener: (t, fn) => { map[t] = (map[t] || []).filter(x => x !== fn); },
      emit: (t, e) => (map[t] || []).slice().forEach(fn => fn(e)),
    };
  };
  const doc = Object.assign(listeners(), { activeElement: null });
  const make = tag => Object.assign(listeners(), {
    tag, children: [], parent: null, isConnected: true, textContent: '', className: '', value: '',
    setAttribute() {},
    appendChild(c) { c.parent = this; this.children.push(c); return c; },
    remove() { this.parent.children = this.parent.children.filter(x => x !== this); },
    contains(n) { return n === this || this.children.some(c => c.contains(n)); },
    focus() { doc.activeElement = this; },
  });
  doc.createElement = make;
  doc.body = Object.assign(make('body'), { classList: { contains: () => false } });
  const win = listeners();
  vm.runInNewContext(read('dialog.js'), { window: win, document: doc, performance: { now: () => now }, setTimeout: () => 0 });
  const all = n => [n, ...n.children.flatMap(all)];
  const trigger = make('button');
  trigger.focus();
  return {
    api: win.FLDialog, doc, trigger,
    later: () => { now += 1000; },
    modals: () => doc.body.children,
    find: label => all(doc.body).find(n => n.tag === 'button' && n.textContent === label),
    input: () => all(doc.body).find(n => n.tag === 'input'),
    click(target, detail = 1) { doc.body.children[0].emit('click', { target, detail, stopPropagation() {} }); },
    key(key, extra = {}) {
      const e = { key, prevented: false, preventDefault() { this.prevented = true; }, stopImmediatePropagation() {}, ...extra };
      win.emit('keydown', e);
      return e;
    },
  };
}

test('confirm: starts on Cancel, resolves the answer and gives focus back', async () => {
  for (const [label, answer] of [['Confirm', true], ['Cancel', false]]) {
    const d = load();
    const p = d.api.confirm('Sure?');
    assert.equal(d.doc.activeElement, d.find('Cancel'));
    d.later(); d.click(d.find(label));
    assert.equal(await p, answer);
    assert.equal(d.modals().length, 0);
    assert.equal(d.doc.activeElement, d.trigger);
  }
});

test('confirm: Escape and the backdrop cancel, Enter never confirms by itself', async () => {
  const d = load();
  let p = d.api.confirm('Sure?');
  d.key('Escape');
  assert.equal(await p, false);
  p = d.api.confirm('Sure?');
  d.later(); d.click(d.modals()[0]);
  assert.equal(await p, false);
  d.api.confirm('Sure?');
  d.doc.activeElement = null;
  assert.equal(d.key('Enter').prevented, true);
  assert.equal(d.modals().length, 1);
  d.find('Confirm').focus();
  assert.equal(d.key('Enter', { repeat: true }).prevented, true, 'a held key does not click');
  assert.equal(d.key('Enter').prevented, false, 'the focused button clicks itself');
});

test('confirm: Tab stays inside the dialog', () => {
  const d = load();
  d.api.confirm('Sure?');
  d.key('Tab'); assert.equal(d.doc.activeElement, d.find('Confirm'));
  d.key('Tab'); assert.equal(d.doc.activeElement, d.find('Cancel'));
  d.key('Tab', { shiftKey: true }); assert.equal(d.doc.activeElement, d.find('Confirm'));
});

test('confirm: double clicks and repeated requests are harmless', async () => {
  const d = load();
  let answers = 0;
  const p = d.api.confirm('First?').then(v => { answers++; return v; });
  assert.equal(await d.api.confirm('Second?'), false);
  assert.equal(await d.api.prompt('Name?'), null);
  assert.equal(d.modals().length, 1);
  d.click(d.find('Confirm')); // too soon: the tail of a double-click on the trigger
  d.later(); d.click(d.find('Confirm'), 2);
  assert.equal(d.modals().length, 1);
  const ok = d.find('Confirm'), modal = d.modals()[0];
  d.click(ok);
  modal.emit('click', { target: ok, detail: 1, stopPropagation() {} });
  d.key('Escape');
  assert.equal(await p, true);
  assert.equal(answers, 1);
});

test('alerts queue behind an open dialog and are not repeated', async () => {
  const d = load();
  const c = d.api.confirm('Sure?');
  const a = d.api.alert('Broke');
  assert.equal(d.api.alert('Broke'), a);
  assert.equal(d.modals().length, 1);
  d.key('Escape');
  assert.equal(await c, false);
  assert.equal(d.modals().length, 1);
  d.later(); d.click(d.find('OK'));
  await a;
  assert.equal(d.modals().length, 0);
});

test('prompt: returns the text, or null on cancel', async () => {
  const d = load();
  let p = d.api.prompt('Name?');
  assert.equal(d.doc.activeElement, d.input());
  d.input().value = 'rift';
  d.key('Enter');
  assert.equal(await p, 'rift');
  p = d.api.prompt('Name?');
  d.key('Escape');
  assert.equal(await p, null);
});
