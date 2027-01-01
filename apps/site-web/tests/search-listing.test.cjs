const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');

const root = path.join(__dirname, '..');
let copy, dist;
const read = f => fs.readFileSync(path.join(dist, f), 'utf8');
before(() => {
  copy = fs.mkdtempSync(path.join(os.tmpdir(), 'fraglink-search-'));
  fs.cpSync(root, copy, { recursive: true, filter: s => !['dist', 'tests'].includes(path.basename(s)) });
  execFileSync('python3', [path.join(copy, 'build.py')], { stdio: 'pipe' });
  dist = path.join(copy, 'dist');
});
after(() => { if (copy) fs.rmSync(copy, { recursive: true, force: true }); });

function attrs(tag) {
  const out = {};
  for (const m of tag.matchAll(/([\w:-]+)="([^"]*)"/g)) out[m[1]] = m[2];
  return out;
}
function tags(html, name) {
  return [...html.matchAll(new RegExp('<' + name + '\\b[^>]*>', 'g'))].map(m => attrs(m[0]));
}
function meta(html, key) {
  return tags(html, 'meta').filter(m => (m.property || m.name) === key).map(m => m.content);
}
function local(url) {
  assert.ok(url.startsWith('/') || url.startsWith('https://playfraglink.com/'), url);
  const u = new URL(url, 'https://playfraglink.com');
  return path.join(dist, u.pathname.slice(1));
}
function pngSize(url) {
  const b = fs.readFileSync(local(url));
  assert.equal(b.subarray(1, 4).toString(), 'PNG', url);
  return [b.readUInt32BE(16), b.readUInt32BE(20)];
}

test('homepage tells search engines the site is Fraglink', () => {
  const h = read('index.html');
  const title = 'Fraglink: Track Your Gaming Hours in Every Game';
  const desc = "Free Windows app that tracks your hours in every game, whatever launcher it's on, and lets friends see what you're playing.";
  assert.ok(title.length < 60);
  assert.equal(h.match(/<title>(.*?)<\/title>/)[1], title);
  assert.deepEqual(meta(h, 'description'), [desc]);
  assert.deepEqual(meta(h, 'og:site_name'), ['Fraglink']);
  for (const k of ['og:title', 'twitter:title']) assert.deepEqual(meta(h, k), [title]);
  for (const k of ['og:description', 'twitter:description']) assert.deepEqual(meta(h, k), [desc]);
  const blocks = [...h.matchAll(/<script type="application\/ld\+json">(.*?)<\/script>/gs)];
  assert.equal(blocks.length, 1);
  const graph = JSON.parse(blocks[0][1])['@graph'];
  const site = graph.find(x => x['@type'] === 'WebSite');
  assert.equal(site.name, 'Fraglink');
  assert.equal(site.alternateName, 'Fraglink app');
  assert.equal(site.url, 'https://playfraglink.com/');
  const org = graph.find(x => x['@type'] === 'Organization');
  assert.equal(org.name, 'Fraglink');
  assert.equal(org.url, 'https://playfraglink.com/');
  assert.ok(org.logo.url.startsWith('https://playfraglink.com/'));
  assert.deepEqual(pngSize(org.logo.url), [192, 192]);
  assert.ok(!read('download.html').includes('application/ld+json'));
});

test('main pages share the Fraglink card with a large preview', () => {
  for (const f of ['index.html', 'download.html', 'games.html', 'games-one.html', 'u.html']) {
    const h = read(f);
    const image = 'https://playfraglink.com/assets/og-card.png';
    assert.deepEqual(meta(h, 'og:image'), [image], f);
    assert.deepEqual(meta(h, 'twitter:image'), [image], f);
    assert.deepEqual(meta(h, 'twitter:card'), ['summary_large_image'], f);
    assert.deepEqual(meta(h, 'og:image:width'), ['1200'], f);
    assert.deepEqual(meta(h, 'og:image:height'), ['630'], f);
    assert.deepEqual(pngSize(image), [1200, 630], f);
    assert.equal(meta(h, 'og:image:alt').length, 1, f);
    assert.match(meta(h, 'og:image:alt')[0], /Fraglink/);
    assert.deepEqual(meta(h, 'twitter:title'), meta(h, 'og:title'), f);
    assert.deepEqual(meta(h, 'twitter:description'), meta(h, 'og:description'), f);
  }
});

test('every page links versioned dark icons', () => {
  const files = dir => fs.readdirSync(dir, { withFileTypes: true }).flatMap(e =>
    e.isDirectory() ? files(path.join(dir, e.name)) : e.name.endsWith('.html') ? [path.join(dir, e.name)] : []);
  for (const f of files(dist)) {
    const links = tags(fs.readFileSync(f, 'utf8'), 'link');
    for (const n of [48, 96, 192]) {
      const l = links.find(x => x.rel === 'icon' && x.sizes === n + 'x' + n);
      assert.ok(l, f + ' ' + n);
      assert.equal(l.type, 'image/png');
      assert.deepEqual(pngSize(l.href), [n, n]);
    }
    const apple = links.find(x => x.rel === 'apple-touch-icon');
    assert.deepEqual(pngSize(apple.href), [180, 180]);
    const svg = links.find(x => x.rel === 'icon' && x.type === 'image/svg+xml');
    assert.match(fs.readFileSync(local(svg.href), 'utf8'), /<rect[^>]+fill="#0D121C"/);
    for (const l of links.filter(x => x.rel === 'icon' || x.rel === 'apple-touch-icon')) {
      assert.match(l.href, /\?v=[0-9a-f]{10}$/);
    }
  }
});

test('image sitemap is listed in robots and its images exist', () => {
  const xml = read('image-sitemap.xml');
  assert.ok(read('robots.txt').includes('Sitemap: https://playfraglink.com/image-sitemap.xml'));
  const images = [...xml.matchAll(/<image:loc>(.*?)<\/image:loc>/g)].map(m => m[1].replace(/&amp;/g, '&'));
  assert.ok(images.length >= 3);
  for (const image of images) {
    assert.ok(image.startsWith('https://playfraglink.com/'), image);
    assert.ok(fs.existsSync(local(image)), image);
  }
});
