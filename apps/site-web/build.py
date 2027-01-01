#!/usr/bin/env python3
"""Build the website into dist/: wrap pages/*.html in layout.html and copy static/.
Usage: python3 build.py   (no dependencies)"""
import hashlib, json, os, re, shutil, sys
from xml.sax.saxutils import escape as xml_escape
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from skeleton import PROFILE_SKELETON
from css_scope import exclude, scope
DIST = os.path.join(HERE, "dist")
shutil.rmtree(DIST, ignore_errors=True)
shutil.copytree(os.path.join(HERE, "static"), DIST)
def asset(name):
    return open(os.path.join(DIST, "assets", name), encoding="utf-8").read()
# Wider than the phone layout: see css_scope.py. Phones load site.css and option-d.css as they are.
# desk-theme.css is only for wider screens.
for name, text in (("desk.css", "\n".join(exclude(asset(f)) for f in ("site.css", "option-d.css", "desk-theme.css"))),
                   ("retro-desk.css", scope(asset("retro.css")))):
    open(os.path.join(DIST, "assets", name), "w", encoding="utf-8").write(text)
# Bundle mobile and desktop stylesheets into one render-blocking CSS file per viewport.
for name, parts in (("phone.css", ("split.css", "site.css", "option-d.css", "readable.css", "motion.css")),
                    ("desk-all.css", ("split.css", "desk.css", "retro-desk.css", "readable.css", "motion.css"))):
    open(os.path.join(DIST, "assets", name), "w", encoding="utf-8").write("\n".join(asset(p) for p in parts))
# everything a page loads, as built
h = hashlib.sha256()
for f in ("split.css", "site.css", "option-d.css", "desk-theme.css", "desk.css", "retro-desk.css", "readable.css", "motion.css", "phone.css", "desk-all.css", "app.js", "admin.js", "hero.js", "skel.js"):
    h.update(asset(f).encode("utf-8"))
v = h.hexdigest()[:10]
ih = hashlib.sha256()
for f in ("favicon.svg", "favicon-32.png", "favicon-48.png", "favicon-96.png", "favicon-192.png", "apple-touch-icon.png"):
    with open(os.path.join(DIST, "assets", f), "rb") as fh:
        ih.update(fh.read())
iv = ih.hexdigest()[:10]
layout = open(os.path.join(HERE, "layout.html")).read().replace("{{iv}}", iv)
# The "Private preview" strip: a Caddy `templates` condition (inside HTML comments) that keeps it
# on beta only. The server evaluates the same markers (apps/server/src/ssr.rs); keep them in step.
BETA_BLOCK = re.compile(r"<!--\{\{if regexMatch [^\n]*?\.Req\.Host\}\}-->\n.*?\n<!--\{\{end\}\}-->\n?", re.S)
assert len(BETA_BLOCK.findall(layout)) == 1, "layout.html: beta strip markers"
# Cloudflare Turnstile site key (public). Widget "Fraglink website": playfraglink.com + beta.
SITEKEY = os.environ.get("FRAGLINK_TURNSTILE_SITEKEY", "0x4AAAAAAFUF0sKGuaUYzQ8H")
# Search engines. Production is playfraglink.com; beta sends noindex headers and Disallow: / (Caddy).
CANON = "https://playfraglink.com"
DESC = "Time well played. Fraglink is a small Windows tray app that tracks your hours in every game, whatever launcher it's on."
# pages search engines may index -> their one canonical address (also in the server's sitemap)
INDEXABLE = {"home": "/", "download": "/download", "news": None, "privacy": "/privacy", "terms": "/terms", "faq": "/faq", "games": "/games", "changelog": "/changelog", "contact": "/contact", "status": "/status", "media": "/media"}
LIVE_PAGES = {"home", "profile", "games", "game", "download"}
OG_IMG = CANON + "/assets/og-card.png"
OG_ALT = "Fraglink, a lightweight gaming tracker for Windows. See what your friends are playing and track your gaming hours."
LOGO = f"{CANON}/assets/favicon-192.png?v={iv}"
HOME_LD = json.dumps({
    "@context": "https://schema.org",
    "@graph": [
        {"@type": "WebSite", "@id": CANON + "/#website", "name": "Fraglink",
         "alternateName": "Fraglink app", "url": CANON + "/",
         "publisher": {"@id": CANON + "/#organization"}},
        {"@type": "Organization", "@id": CANON + "/#organization", "name": "Fraglink",
         "url": CANON + "/",
         "logo": {"@type": "ImageObject", "url": LOGO, "contentUrl": LOGO, "width": 192, "height": 192}},
    ],
}, ensure_ascii=True, separators=(",", ":"))
def seo_tags(page, title, desc):
    og = (f'<meta property="og:type" content="website">\n<meta property="og:site_name" content="Fraglink">\n'
          f'<meta property="og:title" content="{title}">\n<meta property="og:description" content="{desc}">\n'
          f'<meta property="og:image" content="{OG_IMG}">\n<meta property="og:image:width" content="1200">\n'
          f'<meta property="og:image:height" content="630">\n<meta property="og:image:alt" content="{OG_ALT}">\n<meta name="twitter:card" content="summary_large_image">')
    if page in ("home", "download", "games", "game", "profile"):  # the server replaces these on /u/* and /games/*
        og += (f'\n<meta name="twitter:title" content="{title}">\n<meta name="twitter:description" content="{desc}">\n'
               f'<meta name="twitter:image" content="{OG_IMG}">\n<meta name="twitter:image:alt" content="{OG_ALT}">')
    if page == "home":
        og += '\n<script type="application/ld+json">' + HOME_LD.replace("<", '\\u003c') + '</script>'
    if page not in INDEXABLE:  # sign-in, settings, friends, reset, admin, 404, profile template...
        return '<meta name="robots" content="noindex">\n' + og
    path = INDEXABLE[page]
    if path is None:  # news.html also serves /news/<post>: no fixed canonical
        return og
    return f'<link rel="canonical" href="{CANON}{path}">\n<meta property="og:url" content="{CANON}{path}">\n' + og
# One blank row of the games table, repeated for the Games page loading skeleton (one page is 18 rows).
SKEL_ROW = ('<tr><td class="rk"><span class="sk">00</span></td><td class="g"><div class="gi"><span class="gi ic sk"></span>'
            '<span class="gname-m"><a class="sk">Game name here</a><span class="gsub-m"><span class="sk">Genre · Windows</span></span></span></div></td>'
            '<td class="gen"><span class="sk">Genre</span></td><td class="plat"><span class="sk">Windows</span></td>'
            '<td class="bar"><div class="hb"></div></td><td class="n"><span class="sk">0.0 h</span></td></tr>')
for name in sorted(os.listdir(os.path.join(HERE, "pages"))):
    src = open(os.path.join(HERE, "pages", name)).read()
    m = re.match(r"<!--\s*(.*?)\s*-->\n", src)
    meta = dict(kv.split(":", 1) for kv in m.group(1).split("|")) if m else {}
    meta = {k.strip(): v_.strip() for k, v_ in meta.items()}
    body = src[m.end():] if m else src
    title, desc = meta.get("title", "Fraglink"), meta.get("desc", DESC)
    # Retro layout on wider screens for every page that isn't the live one there. Home and
    # Profile mix the two and mark their own retro parts.
    if meta.get("page") not in LIVE_PAGES:
        body = f'<div class="retro">\n{body.strip()}\n</div>'
    assert '"' not in title + desc and "<" not in title + desc, name
    head_extra = (
        '<link rel="preload" as="image" imagesrcset="/assets/hero-fraglink-800.webp 800w, /assets/hero-fraglink.webp 1920w" imagesizes="100vw" fetchpriority="high">\n'
        if meta.get("page") == "home" else ""
    )
    out = (layout.replace("{{seo}}", seo_tags(meta.get("page", ""), title, desc)).replace("{{desc}}", desc)
                 .replace("{{head}}", head_extra)
                 .replace("{{title}}", title).replace("{{page}}", meta.get("page", ""))
                 .replace("{{body}}", body.strip()).replace("{{v}}", v)).replace("__SITEKEY__", SITEKEY)
    out = out.replace("__SKEL_ROWS__", SKEL_ROW * 18).replace("__SKEL_PROFILE__", PROFILE_SKELETON)
    if meta.get("page") in ("privacy", "terms"):  # published legal pages: no "Private preview" strip, even on beta
        out = BETA_BLOCK.sub("", out)
    assert "xfire" not in out.lower(), name
    # Caddy runs these files through its template engine: no other "{{" may reach it
    assert "{{" not in BETA_BLOCK.sub("", out), name
    # "path:connect/battlenet/verify" -> dist/connect/battlenet/verify.html (Caddy: try_files {path}.html)
    dest = os.path.join(DIST, meta["path"].strip("/") + ".html") if meta.get("path") else os.path.join(DIST, name)
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    open(dest, "w").write(out)
# playfraglink.com's robots.txt (beta.playfraglink.com answers its own "Disallow: /" in Caddy)
open(os.path.join(DIST, "robots.txt"), "w").write(open(os.path.join(HERE, "robots.txt")).read())

# Standalone image sitemap, listed in robots.txt; the main sitemap is served by the server.
IMAGE_PAGES = {
    "/": [LOGO, OG_IMG, CANON + "/assets/shot42-friends.png", CANON + "/assets/shot42-games.png", CANON + "/assets/shot42-toast.png"],
    "/download": [OG_IMG, CANON + "/assets/shot42-friends.png"],
    "/games": [OG_IMG],
    "/media": [LOGO, CANON + "/assets/media/fraglink-logo-white.png", CANON + "/assets/shot-friends.png", CANON + "/assets/shot-games.png", CANON + "/assets/shot-toast.png"],
}
image_map = ['<?xml version="1.0" encoding="UTF-8"?>',
             '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">']
for page_path, images in IMAGE_PAGES.items():
    image_map.append(f"  <url>\n    <loc>{xml_escape(CANON + page_path)}</loc>")
    for image in images:
        image_map.append(f"    <image:image><image:loc>{xml_escape(image)}</image:loc></image:image>")
    image_map.append("  </url>")
image_map.append("</urlset>")
with open(os.path.join(DIST, "image-sitemap.xml"), "w", encoding="utf-8") as fh:
    fh.write('\n'.join(image_map) + '\n')
for root, _, files in os.walk(DIST):
    for f in files:
        if f.endswith((".html", ".js", ".css")):
            assert "xfire" not in open(os.path.join(root, f), encoding="utf-8").read().lower(), f
print("built", DIST, "v=" + v)
