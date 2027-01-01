'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const assets = path.join(__dirname, '..', 'static', 'assets');
const app = fs.readFileSync(path.join(assets, 'app.js'), 'utf8');
const motion = fs.readFileSync(path.join(assets, 'motion.css'), 'utf8');

function harness({ reduced = false, observer = true } = {}) {
  const observers = [], mutations = [], timers = [], events = {};
  let mediaChange;
  class El {
    constructor(tag, cls = '') {
      this.tagName = tag; this.children = []; this.parentElement = null; this.nodeType = 1;
      const set = this.classes = new Set(cls.split(' ').filter(Boolean));
      this.classList = {
        add: c => set.add(c), remove: c => set.delete(c), contains: c => set.has(c)
      };
      this.style = { setProperty() {} };
    }
    append(child) { child.parentElement = this; this.children.push(child); return child; }
    remove() {
      if (!this.parentElement) return;
      this.parentElement.children = this.parentElement.children.filter(c => c !== this);
      this.parentElement = null;
    }
    get firstChild() { return this.children[0] || null; }
    get parentNode() { return this.parentElement; }
    get isConnected() { return this === body || !!(this.parentElement && this.parentElement.isConnected); }
    replaceChild(next, old) {
      const i = this.children.indexOf(old);
      assert.notEqual(i, -1);
      this.children[i] = next; next.parentElement = this; old.parentElement = null;
    }
    matches(selector) {
      return selector.split(',').some(s => {
        s = s.trim();
        if (s.startsWith('.')) return this.classes.has(s.slice(1));
        return this.tagName === s;
      });
    }
    closest(selector) {
      for (let e = this; e; e = e.parentElement) if (e.nodeType === 1 && e.matches(selector)) return e;
      return null;
    }
    querySelectorAll(selector) {
      const out = [];
      const walk = e => e.children.forEach(c => {
        if (c.nodeType !== 1) return;
        const hit = selector.split(',').some(s => {
          const parts = s.trim().split(' ');
          if (parts.length === 1) return c.matches(parts[0]);
          return c.matches(parts[1]) && !!c.parentElement && !!c.parentElement.closest(parts[0]);
        });
        if (hit) out.push(c);
        walk(c);
      });
      walk(this);
      return out;
    }
    querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  }
  const body = new El('body'), root = body.append(new El('main'));
  const text = value => ({ nodeType: 3, nodeValue: value, parentElement: null });
  class IO {
    constructor(cb, opts) { this.cb = cb; this.opts = opts; this.targets = new Set(); observers.push(this); }
    observe(e) { this.targets.add(e); }
    unobserve(e) { this.targets.delete(e); }
    disconnect() { this.targets.clear(); }
  }
  class MO {
    constructor(cb) { this.cb = cb; mutations.push(this); }
    observe() { this.active = true; }
    disconnect() { this.active = false; }
  }
  const media = { matches: reduced, addEventListener(k, fn) { mediaChange = fn; } };
  const window = { addEventListener(k, fn) { events[k] = fn; }, MutationObserver: MO };
  if (observer) window.IntersectionObserver = IO;
  const ctx = vm.createContext({
    window, motionOk: () => !media.matches, IntersectionObserver: IO, MutationObserver: MO,
    document: { body, documentElement: body, createElement: tag => new El(tag) },
    matchMedia: () => media, esc: s => String(s),
    $$: (s, r) => (r || document).querySelectorAll(s),
    setTimeout: fn => { timers.push(fn); return timers.length; },
  });
  ctx.$$ = (s, r) => (r || body).querySelectorAll(s);
  vm.runInContext(app.slice(app.indexOf('/* Opening animations run once'), app.indexOf("/* Keep the playing dot's 2 s pulse")), ctx);
  const group = (kind = 'hb') => {
    const section = root.append(new El('section', 'card'));
    const track = section.append(new El('div', kind));
    if (kind === 'bars') {
      const day = track.append(new El('div', 'd'));
      day.append(new El('i', 'b'));
      return track.parentElement;
    }
    track.append(new El('i'));
    return kind === 'msbar' ? track : section;
  };
  const total = root.append(new El('b', 'total'));
  total.append(text('123'));
  const fire = ratio => observers.forEach(o => {
    const entries = [...o.targets].filter(e => e.ratio !== undefined || ratio !== undefined).map(e => ({
      target: e, isIntersecting: ratio > 0, intersectionRatio: ratio,
      rootBounds: { height: 900 }, boundingClientRect: { height: 100 }, intersectionRect: { height: 100 * ratio }
    }));
    if (entries.length) o.cb(entries);
  });
  return {
    ctx, root, body, total, group, fire, observers, mutations, timers, events,
    reduce() { media.matches = true; mediaChange({ matches: true }); },
    changed() { mutations.filter(m => m.active).forEach(m => m.cb([{ removedNodes: [{}] }])); },
    start() { ctx.intro(root, 'page', '.total'); }
  };
}

test('bars and hour digits wait for 30% visibility and animate only once', () => {
  const h = harness();
  const chart = h.group('bars'), milestone = h.group('msbar');
  h.start();
  for (const e of [chart, milestone, h.total.firstChild]) assert.ok(e.classList.contains('fx-wait'));
  assert.ok(h.observers[0].opts.threshold.includes(0.3));
  h.fire(0.1);
  assert.ok(chart.classList.contains('fx-wait'));
  h.fire(0.3);
  assert.ok(chart.classList.contains('fx-grow'));
  assert.ok(milestone.classList.contains('fx-grow'));
  assert.equal(h.total.firstChild.classList.contains('fx-wait'), false);
  h.timers.forEach(fn => fn());
  h.fire(1);
  const replacement = h.group();
  h.start();
  assert.equal(h.observers.length, 1);
  assert.equal(replacement.classList.contains('fx-wait'), false);
  assert.equal(chart.classList.contains('fx-grow'), false);
  assert.equal(h.total.firstChild.nodeValue, '123');
  assert.ok(h.observers.every(o => !o.targets.size));
  assert.ok(h.mutations.every(m => !m.active));
});

test('reduced motion and missing IntersectionObserver leave final content visible', () => {
  for (const opts of [{ reduced: true }, { observer: false }]) {
    const h = harness(opts), g = h.group();
    h.start();
    assert.equal(h.observers.length, 0);
    assert.equal(g.classes.has('fx-wait'), false);
    assert.equal(g.classes.has('fx-grow'), false);
    assert.equal(h.total.firstChild.nodeValue, '123');
  }
});

test('removed or refreshed content releases observers, as do page changes and reduced motion', () => {
  const h = harness(), a = h.group(), b = h.group('bars');
  h.start();
  a.remove(); h.changed();
  assert.equal(h.observers[0].targets.has(a), false);
  assert.equal(a.classList.contains('fx-wait'), false);
  h.reduce();
  assert.equal(b.classList.contains('fx-wait'), false);
  assert.equal(h.total.firstChild.nodeValue, '123');
  assert.equal(h.observers[0].targets.size, 0);

  const p = harness(), g = p.group();
  p.start(); p.events.pagehide();
  assert.equal(g.classList.contains('fx-wait'), false);
  assert.equal(p.observers[0].targets.size, 0);
  assert.ok(p.mutations.every(m => !m.active));
});

test('waiting state uses transforms only and falls back to the final state', () => {
  const block = motion.match(/@media screen and \(prefers-reduced-motion:no-preference\)\{([\s\S]*?)\n\}/);
  assert.ok(block);
  assert.match(block[1], /\.fx-wait \.bars \.b\{[^}]*transform:scaleY\(0\)/);
  assert.match(block[1], /\.fx-wait\.msbar\) i\{[^}]*transform:scaleX\(0\)/);
  assert.match(block[1], /fx-num\.fx-wait fx-d\{/);
  assert.doesNotMatch(block[1], /(?:^|[;{])(?:height|width|margin|padding|display):/);
  assert.match(motion, /\.fx-grow\.msbar\) i/);
});
