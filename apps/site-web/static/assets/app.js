/* Fraglink website: plain JS, no build step. Talks to the server's JSON API with a
   bearer token (kept in localStorage after sign-in). Pages pick their code via <body data-page>. */
(function () {
"use strict";
const API = "/api/v1", TK = "fl_token", UK = "fl_user";
/* Every form posts here if it's ever submitted before its script is ready: never a GET (which
   would put passwords or tokens in the URL and server logs). The server ignores the body. */
const FA = 'method="post" action="/api/v1/form-fallback"';
const TZ = (() => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || ""; } catch (e) { return ""; } })();
const DISCORD = "https://discord.gg/QbaYRtvADj";
const $ = (s, r) => (r || document).querySelector(s);
const $$ = (s, r) => Array.from((r || document).querySelectorAll(s));
const esc = s => String(s == null ? "" : s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const htab = (title, right) => `<span class="tab">${title}</span>${right || ""}`;
const token = () => localStorage.getItem(TK);
/* No inline handlers (the site's Content-Security-Policy blocks them): broken images and a couple
   of buttons are handled here instead, by data attributes. */
document.addEventListener("error", e => {
  const t = e.target;
  if (!t || t.tagName !== "IMG") return;
  if (t.hasAttribute("data-wow-fallback")) { const src = t.getAttribute("data-wow-fallback"); t.removeAttribute("data-wow-fallback"); t.src = src; return; }
  if (t.hasAttribute("data-icon-fallback")) {
    const s = document.createElement("span");
    s.className = ("gi " + (t.className || "")).trim();
    s.textContent = (t.getAttribute("data-icon-fallback") || "?").trim().charAt(0).toUpperCase() || "?";
    t.replaceWith(s);
    return;
  }
  if (t.hasAttribute("data-avatar-fallback")) { t.removeAttribute("data-avatar-fallback"); t.src = "/assets/mark.svg"; return; }
  if (t.hasAttribute("data-orig")) { const src = t.getAttribute("data-orig"); t.removeAttribute("data-orig"); t.src = src; return; }
  if (t.hasAttribute("data-hide-broken")) t.style.visibility = "hidden";
  else if (t.hasAttribute("data-broken-remove")) t.remove();
  else if (t.hasAttribute("data-broken-parent")) { if (t.parentNode) t.parentNode.classList.add("is-broken"); }
  else if (t.hasAttribute("data-broken-swap")) { const s = document.createElement("span"); s.className = ("mtile-none " + t.getAttribute("data-broken-swap")).trim(); s.textContent = "none"; t.replaceWith(s); }
}, true);
document.addEventListener("click", e => {
  const b = e.target.closest && e.target.closest("[data-wall],[data-reload]");
  if (!b) return;
  if (b.hasAttribute("data-reload")) { location.reload(); return; }
  const m = b.closest("section,div").parentNode.querySelector("[data-wmore]");
  if (m) m.hidden = false;
  b.parentNode.remove();
});
// Wowhead tooltips: hover-capable devices only; script loaded the first time a wowhead.com link is on the page.
const WH = (() => {
  const ok = matchMedia("(hover: hover) and (pointer: fine)").matches;
  let st = 0; // 0 none, 1 loading, 2 ready
  const seen = new WeakSet();
  const has = () => { let n = false; document.querySelectorAll('a[href^="https://www.wowhead.com/"],a[href^="https://wowhead.com/"]').forEach(a => { if (!seen.has(a)) { seen.add(a); n = true; } }); return n; };
  const refresh = () => { try { window.$WowheadPower && window.$WowheadPower.refreshLinks(); } catch (e) {} };
  const scan = () => {
    if (!ok || !has()) return;
    if (st === 2) return refresh();
    if (st) return; st = 1;
    window.whTooltips = { colorLinks: false, iconizeLinks: false, renameLinks: false };
    const s = document.createElement("script"); s.src = "https://wow.zamimg.com/js/tooltips.js"; s.async = true;
    s.onload = () => { st = 2; refresh(); }; s.onerror = () => { st = 0; };
    document.head.appendChild(s);
  };
  let t = 0; const later = () => { clearTimeout(t); t = setTimeout(scan, 300); };
  const mine = n => n.nodeType !== 1 || !!(n.closest && n.closest(".wowhead-tooltip,[class^=wowhead]"));
  if (ok) addEventListener("load", () => { later(); new MutationObserver(ms => { if (ms.some(m => [...m.addedNodes].some(n => !mine(n)))) later(); }).observe(document.body, { childList: true, subtree: true }); });
  // Keep the tooltip beside the cursor (Wowhead places it once per link); flip left/up near viewport edges.
  let mx = 0, my = 0, raf = 0;
  const place = () => { raf = 0; const t = document.querySelector(".wowhead-tooltip"); if (!t || t.offsetParent === null && getComputedStyle(t).position !== "fixed") return;
    const w = t.offsetWidth, h = t.offsetHeight, vw = document.documentElement.clientWidth, vh = innerHeight, g = 16;
    let x = mx + g, y = my + g; if (x + w > vw - 4) x = Math.max(4, mx - g - w); if (y + h > vh - 4) y = Math.max(4, my - g - h);
    const fx = getComputedStyle(t).position === "fixed"; t.style.left = (x + (fx ? 0 : scrollX)) + "px"; t.style.top = (y + (fx ? 0 : scrollY)) + "px"; };
  if (ok) document.addEventListener("mousemove", e => { if (!e.target.closest || !e.target.closest('a[href*="wowhead.com/"]')) return; mx = e.clientX; my = e.clientY; if (!raf) raf = requestAnimationFrame(place); }, true);
  if (ok) addEventListener("load", () => new MutationObserver(() => { if (!raf) raf = requestAnimationFrame(place); }).observe(document.body, { childList: true }));
  return { ok, scan };
})();
const me = () => { try { return JSON.parse(localStorage.getItem(UK)); } catch (e) { return null; } };
/* Zone for every day and time shown: the one saved in Settings > Account > Time zone, else the
   browser's (the server resolves weeks the same way, see week.rs `zone`). */
const okZone = z => { if (!z) return false; try { new Intl.DateTimeFormat("en", { timeZone: z }); return true; } catch (e) { return false; } };
const SAVED0 = (() => { const z = (me() || {}).timezone; return okZone(z) ? z : null; })();
const ZONE = SAVED0 || TZ || undefined;
function setSession(t, u) { localStorage.setItem(TK, t); localStorage.setItem(UK, JSON.stringify(u)); }
function clearSession() { localStorage.removeItem(TK); localStorage.removeItem(UK); }


/** Neutral two-button confirm: Cancel and Confirm are equal weight (no primary). */
function confirmEqual(message) {
  return new Promise(resolve => {
    const m = document.createElement("div");
    m.className = "confirm-modal";
    m.innerHTML = `<div class="confirm-box panel" role="dialog" aria-modal="true" aria-label="Confirm">
      <p>${esc(message)}</p>
      <div class="confirm-actions">
        <button type="button" class="btn" data-a="cancel">Cancel</button>
        <button type="button" class="btn" data-a="ok">Confirm</button>
      </div>
    </div>`;
    const done = ok => { m.remove(); resolve(!!ok); };
    const onKey = e => { if (e.key === "Escape") finish(false); };
    const finish = ok => { document.removeEventListener("keydown", onKey); done(ok); };
    m.addEventListener("click", e => {
      const b = e.target.closest("[data-a]");
      if (b) finish(b.dataset.a === "ok");
      else if (e.target === m) finish(false);
    });
    document.addEventListener("keydown", onKey);
    document.body.appendChild(m);
    m.querySelector('[data-a="cancel"]').focus();
  });
}

/* Answers asked for while the feature switches were still loading (see `startEarly`). Each is
   used once, by the first matching read. */
const EARLY = new Map();
async function api(path, opt) {
  opt = opt || {};
  const early = !opt.method && EARLY.get(path);
  if (early) { EARLY.delete(path); return early; }
  const h = {}, t = token();
  if (t) h.Authorization = "Bearer " + t;
  if (opt.body !== undefined) h["Content-Type"] = "application/json";
  let r;
  try {
    r = await fetch(API + path, { method: opt.method || "GET", headers: h, cache: "no-store",
      body: opt.body !== undefined ? JSON.stringify(opt.body) : undefined });
  } catch (e) { const er = new Error("Can't reach Fraglink right now. Check your connection and try again."); er.status = 0; throw er; }
  const txt = await r.text(); let data = null;
  try { data = txt ? JSON.parse(txt) : null; } catch (e) { data = null; }
  // Only a dead sign-in token signs you out ("unauthorized"). Other 401s are a wrong code or
  // password typed into a form (bad_code, bad_credentials) and must keep the session.
  if (r.status === 401 && t && !opt.keepSession && (!data || data.error === "unauthorized")) { clearSession(); }
  if (!r.ok) {
    const er = new Error((data && data.message) || ("Something went wrong (HTTP " + r.status + ")."));
    er.status = r.status; er.code = data && data.error; throw er;
  }
  return data;
}

/* ---------- formatting ---------- */
const nf = new Intl.NumberFormat("en");
function hours(min, opts) {
  min = min || 0;
  if (min <= 0) return opts && opts.zero ? "0 hours" : "-";
  if (min < 60) return playtimeLabel(min).replace("<", "&lt;");
  const h = Math.round(min / 60);
  return nf.format(h) + (h === 1 ? " hour" : " hours");
}
function dur(sec) {
  sec = Math.max(0, Math.round(sec || 0));
  const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60);
  if (h >= 1) return h + (h === 1 ? " hour" : " hours") + (m > 0 ? " " + m + " min" : "");
  return Math.max(1, m) + " min";
}
function since(iso) { return dur((Date.now() - new Date(iso).getTime()) / 1000); }
/* en-AU short September is "Sept" in current CLDR; server-rendered dates (chrono %b) say "Sep".
   Only that whole word changes, so "September" is left alone. */
const sepMonth = s => s.replace(/\bSept\b/g, "Sep");
const shortMonthFmt = opts => { const f = new Intl.DateTimeFormat("en-AU", opts); return { format: d => sepMonth(f.format(d)) }; };
const dayFmt = new Intl.DateTimeFormat("en-AU", { weekday: "long", timeZone: ZONE });
const dateFmt = shortMonthFmt({ day: "numeric", month: "short", timeZone: ZONE });
const fullDate = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: ZONE });
/* Calendar day ("2026-11-04") of an instant in ZONE; a plain day string from the server is
   already a day (in the same zone) and is kept as is. */
const keyFmt = new Intl.DateTimeFormat("en-CA", { year: "numeric", month: "2-digit", day: "2-digit", timeZone: ZONE });
const isDay = d => typeof d === "string" && /^\d{4}-\d{2}-\d{2}$/.test(d);
const dayKey = d => isDay(d) ? d : keyFmt.format(new Date(d));
const dayNo = k => { const [y, m, d] = k.split("-").map(Number); return Date.UTC(y, m - 1, d) / 86400000; };
/* A plain day as a Date at noon UTC, formatted in UTC so it never shifts a day. */
const utcDay = { w: new Intl.DateTimeFormat("en-AU", { weekday: "long", timeZone: "UTC" }), d: shortMonthFmt({ day: "numeric", month: "short", timeZone: "UTC" }), f: shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }) };
const fullDay = d => isDay(d) ? utcDay.f.format(new Date(d + "T12:00:00Z")) : fullDate.format(new Date(d));
const shortDayFmt = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
/* A release timestamp (latest.json pub_date) is dated in ZONE. A browser that reports no zone,
   or bare UTC without the account choosing it, gets the Sydney date the release was made on. */
const releaseZone = ZONE && (SAVED0 || !/^(Etc\/)?(UTC|GMT)$/.test(ZONE)) ? ZONE : "Australia/Sydney";
const releaseFmt = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: releaseZone });
const shortDay = d => {
  try {
    if (isDay(d)) return shortDayFmt.format(new Date(d + "T12:00:00Z"));
    return releaseFmt.format(new Date(d));
  } catch (e) { return fullDay(d); }
};
/* Friends' activity rows from the server: "playing" first, then one per friend/game/day. */
function actDay(i) { return i.kind === "playing" ? "Now" : dayLabel(i.day || i.at); }
function actText(i) {
  const g = isUnlisted(i.game_id) ? "a game" : `<b>${gameLink(i.game_id, i.game_name)}</b>`;
  return i.kind === "playing" ? `is playing ${g} now` : `played ${g} for ${dur(i.duration_s)}`;
}
/* "Today", "Yesterday", a weekday or a date, counted in ZONE. */
function dayLabel(d) {
  const k = dayKey(d), diff = Math.round(dayNo(dayKey(Date.now())) - dayNo(k));
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  const x = new Date(k + "T12:00:00Z");
  if (diff > 0 && diff < 7) return utcDay.w.format(x);
  return utcDay.d.format(x);
}
function lastPlayed(iso) {
  if (!iso) return "-";
  const k = dayKey(iso), diff = Math.round(dayNo(dayKey(Date.now())) - dayNo(k)), x = new Date(k + "T12:00:00Z");
  if (diff === 0) return "Today";
  if (diff > 0 && diff < 7) return utcDay.w.format(x).slice(0, 3);
  return utcDay.d.format(x);
}
const initial = s => esc((s || "?").trim().charAt(0).toUpperCase() || "?");
const tint = s => "c" + ((Array.from(s || "").reduce((a, c) => a + c.charCodeAt(0), 0) % 3) + 1);
const isUnlisted = g => !g || g === "unlisted";
const statusText = p => !p ? "Offline" : p.status === "online" ? "Online" : p.status === "away" ? "Away" : "Offline";
const SPOTIFY_PATH = "M12 0C5.4 0 0 5.4 0 12s5.4 12 12 12 12-5.4 12-12S18.66 0 12 0zm5.521 17.34c-.24.359-.66.48-1.021.24-2.82-1.74-6.36-2.101-10.561-1.141-.418.122-.779-.179-.899-.539-.12-.421.18-.78.54-.9 4.56-1.021 8.52-.6 11.64 1.32.42.18.479.659.301 1.02zm1.44-3.3c-.301.42-.841.6-1.262.3-3.239-1.98-8.159-2.58-11.939-1.38-.479.12-1.02-.12-1.14-.6-.12-.48.12-1.021.6-1.141C9.6 9.9 15 10.561 18.72 12.84c.361.181.54.78.241 1.2zm.12-3.36C15.24 8.4 8.82 8.16 5.16 9.301c-.6.179-1.2-.181-1.38-.721-.18-.601.18-1.2.72-1.381 4.26-1.26 11.28-1.02 15.721 1.621.539.3.719 1.02.419 1.56-.299.421-1.02.599-1.559.3z";
const spotifyIco = () => `<svg class="sp-ico" viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path fill="currentColor" d="${SPOTIFY_PATH}"/></svg>`;
function listenText(p) {
  const L = p && p.listening_to;
  if (!L || !L.track || (p.game_name && p.status !== "offline")) return "";
  return L.artist ? `${L.track} — ${L.artist}` : L.track;
}
function listenOf(f) {
  if (!f) return "";
  if (f.presence) return listenText(f.presence);
  return listenText({ status: f.status, game_name: f.game_name, listening_to: f.listening_to });
}
/* Spotify shows as the icon and the song only. "Listening to" is kept for screen readers. */
function listenChip(listen, cls) {
  if (!listen) return "";
  return `<span class="${cls || "listen-st"}" role="img" aria-label="${esc("Listening to " + listen)}" title="${esc(listen)}">${spotifyIco()}<span class="line">${esc(listen)}</span></span>`;
}
function presenceMark(line, pres) {
  if (!line || line.kind === "listen") return "";
  const cls = line.kind === "playing" ? "online" : (pres && pres.status && pres.status !== "offline" ? pres.status : (line.kind === "offline" ? "offline" : ""));
  return cls ? `<span class="dot ${esc(cls)}"></span>` : "";
}
/* How long the current game has been running: "12 min", "1h 23m". */
const playMins = iso => {
  if (!iso) return "";
  const m = Math.max(1, Math.round((Date.now() - new Date(iso).getTime()) / 60000));
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60), r = m % 60;
  return r ? `${h}h ${r}m` : `${h}h`;
};
function presenceLine(p, withDur) {
  if (!p || p.status === "offline") return { html: `<span class="st-txt">Offline</span>`, title: "Offline", kind: "offline" };
  if (p.game_name) {
    const name = isUnlisted(p.game_id) ? "a game" : p.game_name;
    const dur = withDur && p.session_started_at ? ` · ${playMins(p.session_started_at)}` : "";
    const ico = p.game_id ? icon(p.game_id, p.game_name) : "";
    const title = `Playing ${name}${dur}`;
    const href = p.game_id && !isUnlisted(p.game_id) ? gameHref(p.game_id, name) : "";
    const label = `${ico}<span class="st-txt">${esc(name)}</span>`;
    const game = href ? `<a class="pres-game" href="${esc(href)}">${label}</a>` : label;
    return { html: `<span class="st-verb">Playing </span>${game}${dur ? `<span class="tm">${esc(dur)}</span>` : ""}`, title, kind: "playing" };
  }
  const listen = listenText(p);
  if (listen) return { html: listenChip(listen), title: listen, kind: "listen" };
  const s = p.status === "away" ? "Away" : "Online";
  return { html: `<span class="st-txt">${s}</span>`, title: s, kind: p.status };
}
function qs(name) { return new URLSearchParams(location.search).get(name); }
// Browsers drop tabs and newlines from URLs, so "/\t/host" would leave the site.
function safeNext(n) { return n && n.startsWith("/") && !n.startsWith("//") && !n.includes("\\") && !/[\u0000-\u001f\u007f]/.test(n) ? n : null; }

/* Under an hour shows minutes. */
function playtimeLabel(min) {
  min = Number(min) || 0;
  if (min <= 0) return "0 h";
  if (min < 1) return "<1 min";
  if (min < 60) return Math.round(min) + " min";
  const h = min / 60;
  return h < 100 ? h.toFixed(1) + " h" : new Intl.NumberFormat("en").format(Math.round(h)) + " h";
}
/* Whole-hour totals, except that under an hour shows minutes. Returns HTML. */
function totalLabel(min) {
  return min > 0 && min < 60 ? playtimeLabel(min).replace("<", "&lt;") : new Intl.NumberFormat("en").format(Math.round((min || 0) / 60)) + " h";
}

/* ---------- game icons ---------- */
const iconCache = {};
async function loadIcons(ids) {
  ids = Array.from(new Set(ids.filter(i => i && !isUnlisted(i) && !(i in iconCache))));
  for (let i = 0; i < ids.length; i += 50) {
    const chunk = ids.slice(i, i + 50);
    try {
      const m = await api("/games/icons?ids=" + encodeURIComponent(chunk.join(",")));
      chunk.forEach(id => {
        const v = m && m[id];
        let src = null;
        if (v && v.icon_path) src = v.icon_path; // served from our own domain (/icons/games/...)
        else if (v && v.icon_url) src = v.icon_url;
        iconCache[id] = src;
      });
    } catch (e) { chunk.forEach(id => { iconCache[id] = null; }); }
  }
}
function icon(id, name, cls) {
  const src = iconCache[id];
  if (src) return `<img class="${cls || ""}" src="${esc(src)}" alt="" loading="lazy" width="20" height="20" data-icon-fallback="${esc(name || "?")}">`;
  return `<span class="gi ${cls || ""}">${isUnlisted(id) ? "?" : initial(name)}</span>`;
}
function slugifyGame(s) {
  return String(s || "").toLowerCase().replace(/[''`’]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "game";
}
function gameSlug(id, name, slug) {
  if (slug) return String(slug);
  if (!id) return "";
  return slugifyGame(String(id).replace(/_/g, "-"));
}
function gameHref(id, name, slug) {
  if (!id || isUnlisted(id)) return "";
  const s = gameSlug(id, name, slug);
  return s ? "/games/" + encodeURIComponent(s) : "";
}
function gameLink(id, name, slug, inner) {
  const href = gameHref(id, name, slug);
  const body = inner != null ? inner : esc(name || "");
  const tip = name ? ` title="${esc(name)}"` : "";
  return href ? `<a class="glink" href="${href}"${tip}>${body}</a>` : body;
}
/* A friend's current game: icon (letter when there is none) and name, one link to the game
   page. Unlisted games, and names the server withholds, stay as the plain text it sent. */
function friendGameHtml(id, name) {
  const href = String(id || "").startsWith("manual:") ? "" : gameHref(id, name);
  if (!href) return esc(name || "");
  return `<a class="glink fgame" href="${href}" title="${esc(name || "")}">${icon(id, name)}<span>${esc(name || "")}</span></a>`;
}
/* Staff-verified tick: the same mark and wording as the desktop app. */
const VTICK_TIP = "Fraglink has verified this game&#39;s details and confirmed that playtime tracking works.";
const VTICK = `<i class="vtick" title="${VTICK_TIP}" aria-label="${VTICK_TIP}" role="img"><svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path fill="#3b82f6" d="M8 0l1.9 1.4 2.3-.2.8 2.2 2 1.2-.6 2.3.6 2.3-2 1.2-.8 2.2-2.3-.2L8 16l-1.9-1.4-2.3.2-.8-2.2-2-1.2.6-2.3L1 6.8l2-1.2.8-2.2 2.3.2z"/><path fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M5 8.2l2 2 4-4.2"/></svg></i>`;
function iconLink(id, name, cls, slug) {
  const inner = icon(id, name, cls);
  const href = gameHref(id, name, slug);
  return href ? `<a class="glink-ico" href="${href}" title="${esc(name || "")}">${inner}</a>` : inner;
}

/* ---------- v2 helpers: avatars, game art, bot check ---------- */
const PRESET_GLYPHS = ["\u2694", "\u25C9", "\u25B2", "\u2605", "\u25C6", "\u2726", "\u2663", "\u2699", "\u2620", "\u265B", "\u26A1", "\u271A"];
/* Avatar crop editor: square frame, zoom (slider + wheel), drag to pan, live 184/64/32
   previews. Nothing is sent until Save; the server crops the original (x, y, size in
   source pixels), so GIFs/PNGs keep full quality and transparency. */
function cropEditor(file, onSave) {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file), img = new Image();
    img.onerror = () => { URL.revokeObjectURL(url); reject(new Error("That image couldn't be opened.")); };
    img.onload = () => {
      const W = img.naturalWidth, H = img.naturalHeight;
      if (W < 16 || H < 16) { URL.revokeObjectURL(url); return reject(new Error("That image is too small (at least 16 x 16).")); }
      const V = 320, minSide = Math.min(W, H);
      let side = minSide, cx = W / 2, cy = H / 2; // crop square in source pixels
      const maxZoom = Math.max(1, minSide / 16);
      const m = document.createElement("div");
      m.className = "crop-modal";
      m.innerHTML = `<div class="crop-box panel" role="dialog" aria-modal="true" aria-label="Crop your picture"><h2><span class="tab">Crop your picture</span></h2><div class="body">
        <div class="crop-main"><div class="crop-stage"><canvas width="${V}" height="${V}" data-c></canvas><div class="crop-frame"></div></div>
        <div class="crop-side"><div class="crop-prev"><div><canvas width="184" height="184" data-p="184"></canvas><small>184 profile</small></div>
          <div><canvas width="64" height="64" data-p="64"></canvas><small>64 panels</small><canvas width="32" height="32" data-p="32" style="margin-top:10px"></canvas><small>32 lists</small></div></div></div></div>
        <label class="crop-zoom">Zoom <input type="range" min="1" max="${maxZoom.toFixed(2)}" step="0.01" value="1" data-z></label>
        <p class="hint">Drag to move · scroll or use the slider to zoom. Nothing changes until you press Save.</p>
        <div class="row"><button class="btn dl" type="button" data-save>Save</button><button class="btn" type="button" data-cancel>Cancel</button><span class="crop-err"></span></div></div></div>`;
      document.body.appendChild(m);
      const cv = m.querySelector("[data-c]"), ctx = cv.getContext("2d"), z = m.querySelector("[data-z]");
      const clamp = () => {
        side = Math.min(minSide, Math.max(16, side));
        cx = Math.min(W - side / 2, Math.max(side / 2, cx)); cy = Math.min(H - side / 2, Math.max(side / 2, cy));
      };
      const paint = (c, n) => {
        const g = c.getContext("2d"); g.imageSmoothingQuality = "high";
        g.fillStyle = "#1b1f26"; g.fillRect(0, 0, n, n);
        g.drawImage(img, cx - side / 2, cy - side / 2, side, side, 0, 0, n, n);
      };
      const draw = () => {
        clamp(); paint(cv, V);
        m.querySelectorAll("[data-p]").forEach(c => paint(c, +c.dataset.p));
        z.value = (minSide / side).toFixed(2);
      };
      z.addEventListener("input", () => { side = minSide / +z.value; draw(); });
      cv.addEventListener("wheel", e => { e.preventDefault(); side *= e.deltaY > 0 ? 1.08 : 1 / 1.08; draw(); }, { passive: false });
      let drag = null;
      cv.addEventListener("pointerdown", e => { drag = { x: e.clientX, y: e.clientY, cx, cy }; cv.setPointerCapture(e.pointerId); });
      cv.addEventListener("pointermove", e => { if (!drag) return; const k = side / V; cx = drag.cx - (e.clientX - drag.x) * k; cy = drag.cy - (e.clientY - drag.y) * k; draw(); });
      cv.addEventListener("pointerup", () => { drag = null; });
      const close = () => { m.remove(); URL.revokeObjectURL(url); document.removeEventListener("keydown", esc); };
      const esc = e => { if (e.key === "Escape") { close(); resolve(false); } };
      document.addEventListener("keydown", esc);
      m.querySelector("[data-cancel]").addEventListener("click", () => { close(); resolve(false); });
      m.addEventListener("click", e => { if (e.target === m) { close(); resolve(false); } });
      m.querySelector("[data-save]").addEventListener("click", async e => {
        const b = e.target; b.disabled = true;
        const s = Math.max(16, Math.min(minSide, Math.round(side)));
        const crop = { size: s, x: Math.max(0, Math.min(W - s, Math.round(cx - s / 2))), y: Math.max(0, Math.min(H - s, Math.round(cy - s / 2))) };
        try { await onSave(crop); close(); resolve(true); }
        catch (x) { b.disabled = false; m.querySelector(".crop-err").textContent = x.message; }
      });
      draw();
    };
    img.src = url;
  });
}

/* One public base for profile + signature links (server's FRAGLINK_SITE_URL). */
const siteBase = () => ((me() && me().site_url) || location.origin).replace(/\/$/, "");
const sigUrl = h => siteBase() + "/api/v1/sig/" + encodeURIComponent(h) + ".png";
/** Signature <img> with a friendly placeholder if the PNG 404s (private, test, or network). */
const sigPreview = (handle, cls = "sigimg") => {
  const src = "/api/v1/sig/" + encodeURIComponent(handle) + ".png" + sigBust();
  return `<span class="sigprev"><img class="${cls}" src="${src}" alt="" width="460" height="100" data-broken-parent><span class="sigph">Signature preview will show here for public profiles. New accounts get a default card straight away.</span></span>`;
};
const sigBust = () => "?t=" + Math.floor(Date.now() / 30000);
function avatar(a, size, extra) {
  a = a || { kind: "default", color: 0 };
  const st = `width:${size}px;height:${size}px`, x = extra || "";
  if (a.kind === "upload" && (a.url_184 || a.url_64 || a.url_32 || a.url)) {
    const src = size > 64 ? (a.url_184 || a.url_64 || a.url) : size > 32 ? (a.url_64 || a.url_184 || a.url) : (a.url_32 || a.url_64 || a.url);
    return `<span class="av up ${x}" style="${st}"><img src="${esc(src)}" alt="" loading="lazy" data-avatar-fallback></span>`;
  }
  if (a.kind === "preset") return `<span class="av p c${a.preset % 6} ${x}" style="${st};font-size:${Math.round(size * 0.46)}px" aria-hidden="true">${PRESET_GLYPHS[a.preset % 12]}</span>`;
  return `<span class="av c${(a.color || 0) % 6} ${x}" style="${st}"><img class="mk" src="/assets/mark.svg" alt=""></span>`;
}
/** Friends-list picture: uploaded photo, preset glyph, or default mark. Tinted initial only if the API omitted avatar. */
function friendListAvatar(a, size, handle, name) {
  if (a) return avatar(a, size);
  return `<div class="fa ${tint(handle || "")}">${initial(name || handle)}</div>`;
}
/** Homepage Friends online tile: real avatar plus a corner presence dot. */
function homeFriendAvatar(f, name, st, stLabel) {
  const size = 28;
  const pic = f && f.avatar ? avatar(f.avatar, size) : `<span class="av">${initial(name)}</span>`;
  const cls = f && f.avatar ? "has-av" : tint((f && f.handle) || "");
  return `<div class="fa ${cls}">${pic}<span class="dot ${st}" title="${esc(stLabel)}"></span></div>`;
}
const artUrl = appid => appid ? `/api/v1/art/${encodeURIComponent(appid)}.jpg` : null;
/* Banner art by game id (server picks Steam / Discord directory / admin upload). */
const gartUrl = id => id && !isUnlisted(id) ? `/api/v1/game-art/${encodeURIComponent(id)}.jpg` : null;
function artHue(s) { let h = 0; for (const c of String(s || "")) h = (h * 31 + c.charCodeAt(0)) >>> 0; return h % 6; }
const ART_GRAD = ["#1d3a5f,#0c1522", "#3d2357,#120c1c", "#1f4a3c,#0b1813", "#5a3216,#1a0f07", "#4a1c26,#170a0d", "#26405a,#101820"];
const artGrad = name => { const [a, b] = ART_GRAD[artHue(name)].split(","); return `linear-gradient(135deg,${a},${b})`; };
/* Art with a tasteful fallback: gradient + the game's icon, covered by the picture when it loads. */
function gameArt(id, name, cls) {
  const u = gartUrl(id);
  return `<div class="artbox ${cls || ""}" style="background:${artGrad(name)}"><span class="ai">${iconCache[id] ? icon(id, name) : `<img src="/assets/mark.svg" alt="" style="opacity:.35">`}</span>${u ? `<img class="ov" src="${u}" alt="" loading="lazy" data-broken-remove>` : ""}</div>`;
}
const artBg = (id, name) => { const u = gartUrl(id); return `${u ? `url(${u}) center/cover no-repeat, ` : ""}${artGrad(name)}`; };
function turnstileToken(form) {
  const i = form.querySelector('[name="cf-turnstile-response"]');
  return i ? i.value : null;
}
function turnstileReset() { try { if (window.turnstile) window.turnstile.reset(); } catch (e) { /* ignore */ } }
function loadTurnstile() {
  if (!document.querySelector(".cf-turnstile") || window.turnstile) return;
  const s = document.createElement("script");
  s.src = "https://challenges.cloudflare.com/turnstile/v0/api.js"; s.async = true; s.defer = true;
  document.head.appendChild(s);
}
const cleanSummary = s => String(s || "").replace(/!\[[^\]]*]\([^)]+\)/g, " ").replace(/\[([^\]]+)]\([^)]+\)/g, "$1").replace(/\s+\b(?:at|from|via)\s+(?=https?:\/\/)/gi, " ").replace(/https?:\/\/\S+/gi, "").replace(/[#*_`>~]/g, " ").replace(/\s{2,}/g, " ").replace(/\s+([,.;:])/g, "$1").trim();
const cleanNewsTitle = s => String(s || "").replace(/&times;|&#215;|×|⚔|\uFE0F/g, " ").replace(/\s{2,}/g, " ").trim();
/* Uploaded PNGs have a much smaller WebP copy at <url>.webp. If that doesn't load (an older
   server, or no WebP support) the error handler puts the original back. */
function newsSrc(src) {
  return /^(https:\/\/playfraglink\.com)?\/api\/v1\/news-img\/[a-z0-9]+\.png$/.test(src || "")
    ? `src="${esc(src)}.webp" data-orig="${esc(src)}"` : `src="${esc(src)}"`;
}
const plural = (n, w) => nf.format(n) + " " + w + (n === 1 ? "" : "s");
function hrsShort(min) { min = min || 0; if (min <= 0) return "0"; if (min < 60) return "<1"; return nf.format(Math.round(min / 60)); }

/* ---------- header / footer ---------- */
function renderHeader() {
  const u = me(), page = document.body.dataset.page;
  const nav = $(".nav");
  if (nav) {
    const items = [["home", "/", "Home"]];
    if (u) {
      items.push(["profile", "/u/" + encodeURIComponent(u.handle), "Profile"], ["friends", "/friends", "Friends"], ["games", "/games", "Games"]);
      items.push(["download", "/download", "Download"], ["faq", "/faq", "FAQ"]);
    } else {
      items.push(["download", "/download", "Download"], ["faq", "/faq", "FAQ"], ["games", "/games", "Games"]);
    }
    const mine = page === "profile" && u && location.pathname.toLowerCase() === "/u/" + u.handle.toLowerCase();
    nav.innerHTML = items.map(([k, href, label]) => {
      const on = ((k === page || (k === "games" && page === "game")) && (k !== "profile" || mine)) ? "on" : "";
      const badge = (k === "friends" && LIVE_FRIENDS.incoming > 0)
        ? `<span class="nav-badge" title="${LIVE_FRIENDS.incoming} friend request${LIVE_FRIENDS.incoming === 1 ? "" : "s"}">${LIVE_FRIENDS.incoming > 99 ? "99+" : LIVE_FRIENDS.incoming}</span>`
        : "";
      return `<a href="${href}" class="${on}">${label}${badge}</a>`;
    }).join("");
  }
  const right = $(".top .right");
  if (!right) return;
  if (u) {
    right.innerHTML = `<form class="find" role="search"><input class="search" type="search" name="q" placeholder="Find a player" aria-label="Find a player" autocomplete="off"></form>
      <div class="who-menu"><button type="button" aria-haspopup="true">${avatar(u.avatar, 20, "mini-av")}<span title="@${esc(u.handle)}">${esc(u.display_name || u.handle)}</span> ▾</button>
      <div class="menu" role="menu"><a href="/u/${encodeURIComponent(u.handle)}">My profile</a><a href="/friends">Friends</a><a href="/settings">Account settings</a>${u.staff_role ? '<a href="/admin">Admin</a>' : ""}<hr><button type="button" data-logout>Sign out</button></div></div>`;
    const wm = $(".who-menu", right);
    $("button", wm).addEventListener("click", e => { e.stopPropagation(); wm.classList.toggle("open"); });
    document.addEventListener("click", () => wm.classList.remove("open"));
    $("[data-logout]", right).addEventListener("click", logout);
    $(".find", right).addEventListener("submit", e => {
      e.preventDefault(); const q = e.target.q.value.trim().replace(/^@/, "");
      if (q) location.href = "/u/" + encodeURIComponent(q);
    });
  } else {
    right.innerHTML = `<a class="btn" href="/login${page === "login" ? "" : "?next=" + encodeURIComponent(location.pathname)}">Sign in</a><a class="btn dl" href="/download">Get Fraglink</a>`;
  }
}
async function logout() {
  try { await api("/auth/logout", { method: "POST", keepSession: true }); } catch (e) { /* token may already be gone */ }
  clearSession(); location.href = "/";
}
function requireLogin() {
  if (token()) return true;
  location.replace("/login?next=" + encodeURIComponent(location.pathname + location.search));
  return false;
}
function showErr(el, e) { el.className = "alert err"; el.textContent = e.message || String(e); el.hidden = false; }
function showOk(el, msg) { el.className = "alert ok"; el.textContent = msg; el.hidden = false; }

/* ---------- latest release ---------- */
const once = load => { let p; return () => p || (p = load()); };
const changelog = once(() => fetch(API + "/changelog").then(r => { if (!r.ok) throw new Error("changelog " + r.status); return r.json(); }));
const latest = once(async () => {
  const r = await fetch("/updates/latest.json", { cache: "no-store" });
  if (!r.ok) throw new Error("manifest " + r.status);
  const j = await r.json();
  const p = j.platforms && (j.platforms["windows-x86_64"] || Object.values(j.platforms)[0]);
  return { version: String(j.version || "").replace(/-(\d+)$/, "-dev.$1"), raw: j.version, url: p && p.url, date: j.pub_date, notes: j.notes };
});
/* Short, stable name for the website Download button. The updater still
   uses the versioned URL in /updates/latest.json, so signatures stay as they are. */
const STABLE_DOWNLOAD = "/download/fraglink-setup.exe";
async function fillDownload() {
  const btns = $$("[data-dl]"), vers = $$("[data-ver]");
  /* staff can point the links somewhere else in Admin > Site settings (empty = built in) */
  const links = await featuresReady.then(() => LINKS).catch(() => LINKS);
  $$("[data-link]").forEach(a => { if (links[a.dataset.link]) a.href = links[a.dataset.link]; });
  if (links.link_download) {
    btns.forEach(b => { b.href = links.link_download; b.removeAttribute("aria-disabled"); });
  } else {
    btns.forEach(b => { b.href = STABLE_DOWNLOAD; b.removeAttribute("aria-disabled"); });
  }
  try {
    const l = await latest();
    const date = await releaseDate(l);
    vers.forEach(v => { v.textContent = "Version " + l.version + (date ? " · " + date : "") + " · Windows 10/11, 64-bit"; });
  } catch (e) {
    vers.forEach(v => { v.textContent = "Download's not available right now. Try again in a few minutes."; });
  }
}
/* The date the changelog gives this release, else the manifest's. */
async function releaseDate(l) {
  let src = l.date || "";
  try {
    const hit = ((await changelog()).entries || []).find(e => e.area === "App" && (e.version === l.version || e.version === l.raw));
    if (hit && hit.date) src = hit.date;
  } catch (e) {}
  return src ? shortDay(src) : "";
}

/* ---------- live friends (WebSocket with ?token=, 20s poll fallback) ---------- */
const LIVE_FRIENDS = { incoming: 0, friends: 0, online: 0, list: null, _ws: null, _poll: null, _onChange: [] };
function onFriendsLive(fn) { LIVE_FRIENDS._onChange.push(fn); }
function friendsLiveNotify() {
  renderHeader();
  LIVE_FRIENDS._onChange.forEach(fn => { try { fn(LIVE_FRIENDS); } catch (e) { console.error(e); } });
}
function applyFriendsSnapshot(fl) {
  if (!fl) return;
  LIVE_FRIENDS.list = fl;
  LIVE_FRIENDS.incoming = (fl.incoming && fl.incoming.length) || fl.incoming_count || 0;
  LIVE_FRIENDS.friends = (fl.friends && fl.friends.length) || fl.all || 0;
  const online = fl.online != null ? fl.online
    : (fl.friends || []).filter(f => f.presence && f.presence.status !== "offline").length;
  LIVE_FRIENDS.online = online;
  friendsLiveNotify();
}
async function refreshFriendsLive() {
  if (!token()) return;
  try {
    const fl = await api("/friends");
    applyFriendsSnapshot(fl);
  } catch (e) { /* signed out or offline */ }
}
function friendsWsUrl() {
  const t = token(); if (!t) return null;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return proto + "//" + location.host + "/api/v1/ws?token=" + encodeURIComponent(t);
}
function startFriendsLive() {
  if (!token() || LIVE_FRIENDS._ws || LIVE_FRIENDS._poll) return;
  refreshFriendsLive();
  const url = friendsWsUrl();
  let usePoll = !url || typeof WebSocket === "undefined";
  if (!usePoll) {
    try {
      const ws = new WebSocket(url);
      LIVE_FRIENDS._ws = ws;
      let ping = null;
      ws.onopen = () => {
        ping = setInterval(() => { try { ws.send(JSON.stringify({ type: "ping" })); } catch (e) {} }, 30000);
      };
      ws.onmessage = ev => {
        let m; try { m = JSON.parse(ev.data); } catch (e) { return; }
        if (!m || !m.type) return;
        if (m.type === "hello" && m.friends) applyFriendsSnapshot(m.friends);
        else if (m.type === "friend_request" || m.type === "friend_accepted" || m.type === "friend_removed" || m.type === "presence") {
          // Re-fetch so counts and lists stay exact (presence alone doesn't change request counts).
          refreshFriendsLive();
        }
      };
      ws.onclose = () => {
        LIVE_FRIENDS._ws = null;
        if (ping) clearInterval(ping);
        // fall back to polling if the socket drops
        if (token() && !LIVE_FRIENDS._poll) {
          LIVE_FRIENDS._poll = setInterval(() => {
            if (document.visibilityState === "visible") refreshFriendsLive();
          }, 20000);
        }
      };
      ws.onerror = () => { try { ws.close(); } catch (e) {} };
    } catch (e) { usePoll = true; LIVE_FRIENDS._ws = null; }
  }
  if (usePoll && !LIVE_FRIENDS._poll) {
    LIVE_FRIENDS._poll = setInterval(() => {
      if (document.visibilityState === "visible") refreshFriendsLive();
    }, 20000);
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && token()) refreshFriendsLive();
  });
}

/* ---------- pages ---------- */
/* provider logos (Simple Icons paths): profile badges and the Battle.net verify page */
const BRAND = { steam: ["Steam", "#66c0f4", "M11.979 0C5.678 0 .511 4.86.022 11.037l6.432 2.658c.545-.371 1.203-.59 1.912-.59.063 0 .125.004.188.006l2.861-4.142V8.91c0-2.495 2.028-4.524 4.524-4.524 2.494 0 4.524 2.031 4.524 4.527s-2.03 4.525-4.524 4.525h-.105l-4.076 2.911c0 .052.004.105.004.159 0 1.875-1.515 3.396-3.39 3.396-1.635 0-3.016-1.173-3.331-2.727L.436 15.27C1.862 20.307 6.486 24 11.979 24c6.627 0 11.999-5.373 11.999-12S18.605 0 11.979 0zM7.54 18.21l-1.473-.61c.262.543.714.999 1.314 1.25 1.297.539 2.793-.076 3.332-1.375.263-.63.264-1.319.005-1.949s-.75-1.121-1.377-1.383c-.624-.26-1.29-.249-1.878-.03l1.523.63c.956.4 1.409 1.5 1.009 2.455-.397.957-1.497 1.41-2.454 1.012H7.54zm11.415-9.303c0-1.662-1.353-3.015-3.015-3.015-1.665 0-3.015 1.353-3.015 3.015 0 1.665 1.35 3.015 3.015 3.015 1.663 0 3.015-1.35 3.015-3.015zm-5.273-.005c0-1.252 1.013-2.266 2.265-2.266 1.249 0 2.266 1.014 2.266 2.266 0 1.251-1.017 2.265-2.266 2.265-1.253 0-2.265-1.014-2.265-2.265z"], bnet: ["Battle.net", "#00aeff", "M18.94 8.296C15.9 6.892 11.534 6 7.426 6.332c.206-1.36.714-2.308 1.548-2.508 1.148-.275 2.4.48 3.594 1.854.782.102 1.71.28 2.355.429C12.747 2.013 9.828-.282 7.607.565c-1.688.644-2.553 2.97-2.448 6.094-2.2.468-3.915 1.3-5.013 2.495-.056.065-.181.227-.137.305.034.058.146-.008.194-.04 1.274-.89 2.904-1.373 5.027-1.676.303 3.333 1.713 7.56 4.055 10.952-1.28.502-2.356.536-2.946-.087-.812-.856-.784-2.318-.19-4.04a26.764 26.764 0 0 1-.807-2.254c-2.459 3.934-2.986 7.61-1.143 9.11 1.402 1.14 3.847.725 6.502-.926 1.505 1.672 3.083 2.74 4.667 3.094.084.015.287.043.332-.034.034-.06-.08-.124-.131-.149-1.408-.657-2.64-1.828-3.964-3.515 2.735-1.929 5.691-5.263 7.457-8.988 1.076.86 1.64 1.773 1.398 2.595-.336 1.131-1.615 1.84-3.403 2.185a27.697 27.697 0 0 1-1.548 1.826c4.634.16 8.08-1.22 8.458-3.565.286-1.786-1.295-3.696-4.053-5.17.696-2.139.832-4.04.346-5.588-.029-.08-.106-.27-.196-.27-.068 0-.067.13-.063.187.135 1.547-.263 3.2-1.062 5.19zm-8.533 9.869c-1.96-3.145-3.09-6.849-3.082-10.594 3.702-.124 7.474.748 10.714 2.627-1.743 3.269-4.385 6.1-7.633 7.966h.001z"], discord: ["Discord", "#5865f2", "M20.317 4.3698a19.7913 19.7913 0 00-4.8851-1.5152.0741.0741 0 00-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 00-.0785-.037 19.7363 19.7363 0 00-4.8852 1.515.0699.0699 0 00-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 00.0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 00.0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 00-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 01-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 01.0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 01.0785.0095c.1202.099.246.1981.3728.2924a.077.077 0 01-.0066.1276 12.2986 12.2986 0 01-1.873.8914.0766.0766 0 00-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 00.0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 00.0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 00-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z"], spotify: ["Spotify", "#1db954", SPOTIFY_PATH] };
const pages = {};

/* ---------- /changelog: All / App / Website tabs, 8 entries a page ---------- */
/* Entries come from the API only, and only hold what players notice. */
const CL_PARTS = [["Features", "new"], ["Improvements", "changes"], ["Fixes", "fixes"]];
/* The monthly history entries (October, November and December 2026) show as "December 2026". */
const CL_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const CL_MONTH_ENTRIES = new Set(["2026-10-31", "2026-11-30", "2026-12-30"]);
function clMonth(e) {
  const m = /^(\d{4})-(\d{2})-\d{2}$/.exec(e.date || "");
  return m && CL_MONTH_ENTRIES.has(e.date) ? CL_MONTHS[+m[2] - 1] + " " + m[1] : e.label;
}
function clSection(e) {
  const list = (h, items, html) => items && items.length && html !== "" ? `<h4>${h}</h4><div class="md-content">${typeof html === "string" ? html : `<ul>${items.map(i => `<li>${esc(i)}</li>`).join("")}</ul>`}</div>` : "";
  const sec = document.createElement("section");
  sec.className = "panel"; sec.dataset.k = e.area; sec.dataset.date = e.date;
  sec.innerHTML = `<h2>${htab(`<span class="cl-tag ${esc(e.area)}">${esc(e.area)}</span>${esc(clMonth(e))}`)}</h2><div class="body">${e.version ? `<h3>${esc(e.version)}</h3>` : ""}${list("Features", e.new, e.new_html)}${list("Improvements", e.changes, e.changes_html)}${list("Fixes", e.fixes, e.fixes_html)}</div>`;
  return sec;
}
pages.changelog = async () => {
  const pager = $(".cl-pager"), empty = $(".cl-empty");
  if (!pager || !empty) return;
  const note = $(".body", empty);
  let none = "No changelog entries yet.";
  note.textContent = "Loading the changelog…";
  try {
    const d = await changelog();
    $$(".changelog section[data-k]").forEach(el => el.remove());
    (d.entries || []).forEach(e => pager.before(clSection(e)));
  } catch (e) { none = "The changelog couldn't be loaded. Please try again in a few minutes."; }
  note.textContent = none;
  const PER = 8, tabs = $$(".cl-tabs button");
  let f = "All", p = 1;
  const render = () => {
    const secs = $$(".changelog section[data-k]");
    const shown = secs.filter(s => { s.hidden = true; return f === "All" || s.dataset.k === f; });
    const n = Math.ceil(shown.length / PER); if (p > n) p = n || 1;
    shown.slice((p - 1) * PER, p * PER).forEach(s => { s.hidden = false; });
    empty.hidden = shown.length > 0;
    pager.innerHTML = "";
    if (n > 1) for (let i = 1; i <= n; i++) {
      const a = document.createElement("a"); a.href = "#"; a.textContent = i;
      if (i === p) { a.className = "on"; a.setAttribute("aria-current", "page"); }
      a.addEventListener("click", e => { e.preventDefault(); p = i; render(); $(".changelog").scrollIntoView({ block: "start" }); });
      pager.appendChild(a);
    }
  };
  tabs.forEach(b => b.addEventListener("click", () => { f = b.dataset.f; p = 1; tabs.forEach(x => { x.classList.toggle("on", x === b); x.setAttribute("aria-pressed", x === b); }); render(); }));
  render();
};

/* ---------- /connect/wow: upload FraglinkPlayed.lua by hand, same checks as the app ---------- */
pages.wowupload = async () => {
  const el = $("#wu");
  if (!token()) {
    el.innerHTML = `<h2><span class="tab">Sign in to connect World of Warcraft</span></h2><div class="body"><p>Sign in to upload /played hours and connect your characters.</p><p><a class="btn dl" href="/login?next=${encodeURIComponent(location.pathname + location.search)}">Sign in</a> <a class="btn" href="/signup">Create an account</a></p></div>`;
    return;
  }
  const plural = (n, one, many) => `${nf.format(n)} ${n === 1 ? one : (many || one + "s")}`;
  const STEPS = [["read", "Reading the file"], ["send", "Sending it securely to Fraglink"], ["check", "Checking signatures, BattleTag and /played history"], ["match", "Matching your Battle.net characters"]];
  const PATHS = {
    wow: "World of Warcraft\\_retail_\\WTF\\Account\\<ACCOUNT>\\SavedVariables\\FraglinkPlayed.lua",
    wow_forever: "World of Warcraft\\_forever_\\WTF\\Account\\<ACCOUNT>\\SavedVariables\\FraglinkPlayed.lua",
  };
  const asked = new URLSearchParams(location.search);
  const raw = (asked.get("version") || asked.get("game") || "retail").toLowerCase();
  let game = raw === "forever" || raw === "wow_forever" ? "wow_forever" : "wow";
  el.innerHTML = `<div class="wu-page">
    <div class="seg wow-version-switch" role="tablist" aria-label="Which version to upload"><button type="button" role="tab" data-ver="wow">Retail</button><button type="button" role="tab" data-ver="wow_forever">Forever</button></div>
    <h2 data-title>Upload Retail /played</h2>
    <p class="sub">Log in to each character with the addon on, then /reload or log out so WoW saves the file.</p>
    <div class="alert info" data-bnwarn hidden>Heads up: Retail uploads only count once Battle.net is linked and the character's verified. <a href="/connect/battlenet" data-bnlink>Link Battle.net</a></div>
    <div class="wu-addon"><a class="btn" href="https://www.curseforge.com/wow/addons/fraglink-played" target="_blank" rel="noopener">Get the addon</a><p class="sub wu-fl" data-flnote>Using Forever Link? <a href="https://www.curseforge.com/wow/addons/forever-link" target="_blank" rel="noopener">That works too</a></p></div>
    <div class="wu-paths" data-paths></div>
    <form class="wu-form" data-form>
      <input type="hidden" name="game" value="wow">
      <div class="wu-row"><input type="file" name="f" accept=".lua" required aria-label="FraglinkPlayed.lua or ForeverLink.lua"> <button class="btn" type="submit">Upload Retail /played</button></div>
    </form>
    <p class="sub">Got more than one WoW account? Upload each one's file.</p>
  </div>
    <ol class="bv-steps" data-steps hidden>${STEPS.map(([k, t]) => `<li data-s="${k}"><span class="bv-ic"></span><b>${t}</b><small></small></li>`).join("")}</ol>
    <div data-res></div>`;
  const step = (k, state, note) => { const li = $(`[data-s="${k}"]`, el); li.className = state; if (note != null) $("small", li).textContent = note; };
  const res = $("[data-res]", el), form = $("[data-form]", el), steps = $("[data-steps]", el);
  // Retail characters only count once verified on a linked Battle.net account; Forever counts without.
  let bnLinked = true;
  const bnWarn = () => { $("[data-bnwarn]", el).hidden = bnLinked || game !== "wow"; };
  api("/me/bnet").then(s => { bnLinked = !!(s && s.linked); bnWarn(); }).catch(() => {});
  $("[data-bnlink]", el).addEventListener("click", async e => {
    e.preventDefault();
    try { const r = await api("/connect/bnet/start", { method: "POST" }); location.href = r.url; } catch { location.href = "/connect/battlenet"; }
  });
  const setGame = next => {
    game = next === "wow_forever" ? "wow_forever" : "wow";
    form.game.value = game;
    const label = game === "wow_forever" ? "Forever" : "Retail";
    $("[data-title]", el).textContent = `Upload ${label} /played`;
    $("button[type=submit]", form).textContent = `Upload ${label} /played`;
    const order = game === "wow_forever" ? ["wow_forever", "wow"] : ["wow", "wow_forever"];
    const names = { wow: "Retail", wow_forever: "Forever" };
    $("[data-paths]", el).innerHTML = order.map(id => `<p class="${id === game ? "on" : ""}"><span>${names[id]}</span><code>${esc(PATHS[id])}</code>${id === "wow" ? `<code>or ${esc(PATHS.wow.replace("FraglinkPlayed.lua", "ForeverLink.lua"))}</code>` : ""}</p>`).join("");
    // Retail players may use the Fraglink /played addon or Forever Link; Forever only has FraglinkPlayed.lua.
    form.f.setAttribute("aria-label", game === "wow" ? "FraglinkPlayed.lua or ForeverLink.lua" : "FraglinkPlayed.lua");
    $$("[data-ver]", el).forEach(b => { const on = b.dataset.ver === game; b.classList.toggle("on", on); b.setAttribute("aria-selected", on ? "true" : "false"); });
    // Forever Link is a Retail addon, so its line only shows on the Retail tab.
    $("[data-flnote]", el).hidden = game !== "wow";
    bnWarn();
  };
  setGame(game);
  el.addEventListener("click", e => { const b = e.target.closest("[data-ver]"); if (b) setGame(b.dataset.ver); });
  const R = { wow_checksum: "Edited after the game saved it", wow_battletag: "From a different Battle.net account", wow_old_addon: "Addon too old, update it",
    wow_decrease: "/played went down", wow_impossible: "/played grew faster than real time", wow_clock: "Saved with a wrong clock" };
  let rows = [], sortBy = "played", dir = -1, showAll = false, totals = null;
  const CAP = 25;
  const STATUS = { v: [0, "vbadge", "Verified"], s: [1, "srbadge", "Not verified"], r: [2, "badbadge", "Rejected"] };
  const draw = () => {
    if (!totals) return;
    const key = { name: r => r.name.toLowerCase(), realm: r => r.realm.toLowerCase(), level: r => r.level || 0, played: r => r.played_min, status: r => STATUS[r.st][0] }[sortBy];
    const list = rows.slice().sort((a, c) => { const x = key(a), y = key(c); return (x < y ? -1 : x > y ? 1 : 0) * dir || c.played_min - a.played_min; });
    const shown = showAll ? list : list.slice(0, CAP);
    const th = (k, t) => `<th><button type="button" data-sort="${k}" class="wu-sort${sortBy === k ? " on" : ""}">${t}${sortBy === k ? (dir < 0 ? " ▾" : " ▴") : ""}</button></th>`;
    const cls = c => c ? c.charAt(0) + c.slice(1).toLowerCase().replace(/knight$/, " Knight").replace(/hunter$/, " Hunter") : "";
    res.innerHTML = `<h3>Results</h3>
      <div class="wu-tot"><div><b>${hours(totals.verified, { zero: true })}</b><small>Verified</small></div>${totals.unverified ? `<div class="wu-nc"><b>${hours(totals.unverified)}</b><small>Not verified</small></div>` : ""}</div>
      ${rows.length ? `<div class="wu-scroll"><table class="wu-t"><thead><tr>${th("name", "Character")}${th("realm", "Realm")}${th("level", "Class / level")}${th("played", "Hours played")}${th("status", "Status")}</tr></thead><tbody>
      ${shown.map(r => `<tr><td><b>${esc(r.name)}</b></td><td>${wowRealm(r) ? esc(wowRealm(r)) + " " : ""}<span class="sub">${esc((r.region || "").toUpperCase())}${r.game_id === "wow_forever" ? " · Forever" : ""}</span></td>
        <td>${esc([cls(r.class), r.level ? "level " + r.level : ""].filter(Boolean).join(" · ")) || `<span class="sub">–</span>`}</td>
        <td class="num">${hours(r.played_min)}${r.chg ? `<br><small class="sub">${esc(r.chg)}</small>` : ""}</td><td><span class="${STATUS[r.st][1]}">${STATUS[r.st][2]}</span>${r.why ? `<br><small class="sub">${esc(r.why)}</small>` : r.st === "s" ? `<br><small class="sub"><a href="/connect/battlenet/verify">Verify WoW characters</a></small>` : ""}</td></tr>`).join("")}</tbody></table></div>
      ${list.length > CAP ? `<p><button class="btn sm" type="button" data-more>${showAll ? "Show fewer" : `Show all ${plural(list.length, "character")}`}</button></p>` : ""}` : `<p class="sub">No characters uploaded yet.</p>`}
      <p><a class="btn" href="/connect/battlenet/verify">Verify characters</a> <a class="btn" href="/settings#wow">Back to World of Warcraft</a></p>`;
  };
  res.addEventListener("click", e => {
    const s = e.target.closest("[data-sort]");
    if (s) { const k = s.dataset.sort; dir = sortBy === k ? -dir : (k === "played" || k === "level" ? -1 : 1); sortBy = k; draw(); return; }
    if (e.target.closest("[data-more]")) { showAll = !showAll; draw(); }
  });
  form.addEventListener("submit", async e => {
    e.preventDefault();
    const f = form.f.files[0]; if (!f) return;
    const btn = $("button[type=submit]", form); btn.disabled = true;
    steps.hidden = false; res.innerHTML = ""; STEPS.forEach(([k]) => step(k, "", ""));
    const fail = (k, x) => { step(k, "bad", x.message || String(x)); btn.disabled = false; };
    step("read", "run");
    if (f.size > 1024 * 1024) return fail("read", new Error(form.game.value === "wow" ? "That file is over 1 MB. Pick FraglinkPlayed.lua or ForeverLink.lua from SavedVariables." : "That file is over 1 MB. Pick FraglinkPlayed.lua from SavedVariables."));
    let text;
    try { text = await f.text(); } catch (x) { return fail("read", new Error("Couldn't read that file.")); }
    if (!/FraglinkPlayedDB/.test(text)) return fail("read", new Error(form.game.value === "wow" ? "That isn't a FraglinkPlayed.lua or ForeverLink.lua file." : "That isn't a FraglinkPlayed.lua file."));
    step("read", "ok", `${f.name} · ${nf.format(Math.ceil(f.size / 1024))} KB`);
    step("send", "run");
    let u;
    try { u = await api("/hours/wow_played/file", { method: "POST", body: { game_id: form.game.value, text } }); }
    catch (x) { return fail(x.code === "no_characters" || x.code === "too_big" ? "read" : "send", x); }
    step("send", "ok", "Received");
    const rej = u.rejected.length, unch = u.unchanged.length;
    const gained = (u.changes || []).reduce((a, c) => a + (c.delta_s || 0), 0);
    step("check", rej ? "warn" : "ok", [plural(u.found, "character") + " in the file", u.accepted ? `${nf.format(u.accepted)} updated` : "", gained > 0 ? `+${(gained / 3600).toFixed(1)} hours since last upload` : u.accepted && u.changes && u.changes.length && !u.changes.some(c => c.first) ? "no new hours since last upload" : "", unch ? `${nf.format(unch)} already up to date` : "", rej ? `${nf.format(rej)} rejected` : ""].filter(Boolean).join(" · "));
    step("match", "run");
    let m;
    try { m = await api("/me/wow"); } catch (x) { return fail("match", x); }
    const game = form.game.value, mine = m.characters.filter(c => c.game_id === game);
    const nv = mine.filter(c => c.verified).length;
    step("match", m.bnet === "linked" ? "ok" : "warn", m.bnet === "none" ? "Battle.net isn't linked." : m.bnet === "reconnect" ? "Reconnect Battle.net to verify characters." : `${nf.format(nv)} of ${plural(mine.length, "character")} verified`);
    const ck = c => [c.region, c.realm, c.name].join("|").toLowerCase();
    const chg = new Map((u.changes || []).map(c => [ck(c), c.first ? "First upload" : c.delta_s > 0 ? `+${(c.delta_s / 3600).toFixed(1)} hours since last upload` : "No change since last upload"]));
    rows = mine.map(c => ({ ...c, st: c.verified ? "v" : "s", chg: chg.get(ck(c)) }))
      .concat(u.rejected.map(r => ({ ...r, game_id: game, st: "r", why: R[r.reason] || r.detail })));
    totals = { verified: mine.filter(c => c.verified).reduce((a, c) => a + c.played_min, 0), unverified: mine.filter(c => !c.verified).reduce((a, c) => a + c.played_min, 0) };
    showAll = false; draw();
    btn.disabled = false; form.reset(); setGame(game);
  });
};

/* ---------- /connect/battlenet/verify: the real verification steps, shown as they run ---------- */
/* ---------- WoW icons (Blizzard render CDN through /api/v1/wow/icons, cached by the server) ---------- */
// Faction comes from Blizzard, never from a character's race or class.
const factionCrest = value => {
  const faction = String(value || "").toUpperCase();
  if (faction !== "HORDE" && faction !== "ALLIANCE") return "";
  const name = faction === "HORDE" ? "Horde" : "Alliance";
  const asset = `/assets/wow-factions/${faction.toLowerCase()}`;
  return `<img class="faction-crest" src="${asset}-64.webp" srcset="${asset}-128.webp 2x" width="16" height="18" alt="${name}" title="${name}" decoding="async">`;
};
// Forever characters have no realm; the ruleset (PvP, Normal, …) is the server name.
const wowRealm = c => (c.realm || c.ruleset || "").trim();
const WOW_GUILD_ARMORY = /^https:\/\/worldofwarcraft\.blizzard\.com\/[a-z]{2}-[a-z]{2}\/(?:worldsoul\/[a-z]+|forever\/[a-z]+)\/armory\/guild\/[^?#]+$/i;
const wowGuildArmory = (c, d) => {
  const u = (d && d.guild && d.guild.armory) || (c && c.guild_armory) || "";
  return typeof u === "string" && WOW_GUILD_ARMORY.test(u) ? u : "";
};
const wowGuildText = (name, href, extra = "") => {
  const label = `&lt;${esc(name)}&gt;`;
  const link = href ? `<a href="${esc(href)}" target="_blank" rel="noopener">${label}</a>` : label;
  return `${link}${extra}`;
};
// The popup's fresh Blizzard profile should show on the same character's cards.
const syncWowCardFromDetails = (c, d) => {
  if (!c || !d || d.status === "missing") return;
  if (d.level != null) c.level = d.level;
  if (d.class) c.class = d.class;
  if (d.race) c.race = d.race;
  if (d.spec) c.spec = d.spec;
  if (d.faction) c.faction = String(d.faction).toUpperCase();
  if (d.guild && d.guild.name && c.show_guild) {
    c.guild = d.guild.name;
    const href = wowGuildArmory(null, d) || "";
    c.guild_armory = href || null;
  }
  const id = String(c.id || "");
  if (!id || typeof document === "undefined" || !document.querySelectorAll) return;
  document.querySelectorAll(`[data-wcid="${id}"]`).forEach(n => {
    const lv = n.querySelector(".wc-lv");
    if (lv && c.level != null) lv.textContent = "Level " + c.level;
    const cl = n.querySelector(".wc-cl");
    if (cl && c.class) {
      cl.textContent = WOW.cls(c.class);
      n.style.setProperty("--cls", WOW.color(c.class));
    }
    const g = n.querySelector(".wc-g");
    if (g && c.guild) g.innerHTML = wowGuildText(c.guild, wowGuildArmory(c, d));
  });
};

const groupWowRealms = rows => {
  const groups = new Map();
  for (const c of rows) {
    const realm = wowRealm(c) || (c.game_id === "wow_forever" ? "Forever" : "Unknown server"), region = (c.region || "").toUpperCase();
    const key = realm.toLowerCase() + "|" + region;
    if (!groups.has(key)) groups.set(key, { realm, region, rows: [] });
    groups.get(key).rows.push(c);
  }
  const realms = [...groups.values()];
  const regions = new Map();
  for (const g of realms) {
    const key = g.realm.toLowerCase();
    if (!regions.has(key)) regions.set(key, new Set());
    regions.get(key).add(g.region);
  }
  return realms.sort((a, b) => b.rows.length - a.rows.length || a.realm.localeCompare(b.realm, "en", { sensitivity: "base" }) || a.region.localeCompare(b.region)).map(g => ({ ...g, showRegion: regions.get(g.realm.toLowerCase()).size > 1 }));
};
const WOW = (() => {
  const S = { WARRIOR: [["Arms", "ability_warrior_savageblow"], ["Fury", "ability_warrior_innerrage"], ["Protection", "ability_warrior_defensivestance"]],
    PALADIN: [["Holy", "spell_holy_holybolt"], ["Protection", "ability_paladin_shieldofthetemplar"], ["Retribution", "spell_holy_auraoflight"]],
    HUNTER: [["Beast Mastery", "ability_hunter_bestialdiscipline"], ["Marksmanship", "ability_hunter_focusedaim"], ["Survival", "ability_hunter_camouflage"]],
    ROGUE: [["Assassination", "ability_rogue_deadlybrew"], ["Outlaw", "ability_rogue_waylay"], ["Subtlety", "ability_stealth"]],
    PRIEST: [["Discipline", "spell_holy_powerwordshield"], ["Holy", "spell_holy_guardianspirit"], ["Shadow", "spell_shadow_shadowwordpain"]],
    DEATHKNIGHT: [["Blood", "spell_deathknight_bloodpresence"], ["Frost", "spell_deathknight_frostpresence"], ["Unholy", "spell_deathknight_unholypresence"]],
    SHAMAN: [["Elemental", "spell_nature_lightning"], ["Enhancement", "spell_shaman_improvedstormstrike"], ["Restoration", "spell_nature_magicimmunity"]],
    MAGE: [["Arcane", "spell_holy_magicalsentry"], ["Fire", "spell_fire_firebolt02"], ["Frost", "spell_frost_frostbolt02"]],
    WARLOCK: [["Affliction", "spell_shadow_deathcoil"], ["Demonology", "spell_shadow_metamorphosis"], ["Destruction", "spell_shadow_rainoffire"]],
    MONK: [["Brewmaster", "spell_monk_brewmaster_spec"], ["Mistweaver", "spell_monk_mistweaver_spec"], ["Windwalker", "spell_monk_windwalker_spec"]],
    DRUID: [["Balance", "spell_nature_starfall"], ["Feral", "ability_druid_catform"], ["Guardian", "ability_racial_bearform"], ["Restoration", "spell_nature_healingtouch"]],
    DEMONHUNTER: [["Havoc", "ability_demonhunter_specdps"], ["Vengeance", "ability_demonhunter_spectank"], ["Devourer", "classicon_demonhunter"]],
    EVOKER: [["Devastation", "classicon_evoker_devastation"], ["Preservation", "classicon_evoker_preservation"], ["Augmentation", "classicon_evoker_augmentation"]] };
  const NAMES = { DEATHKNIGHT: "Death Knight", DEMONHUNTER: "Demon Hunter" };
  const RACE = { "Human": "c:human", "Dwarf": "c:dwarf", "Night Elf": "c:nightelf", "Gnome": "c:gnome", "Draenei": "c:draenei", "Pandaren": "c:pandaren",
    "Orc": "c:orc", "Undead": "c:undead", "Tauren": "c:tauren", "Troll": "c:troll", "Blood Elf": "c:bloodelf", "Goblin": "r:goblin", "Worgen": "r:worgen",
    "Void Elf": "a:voidelf", "Lightforged Draenei": "a:lightforgeddraenei", "Dark Iron Dwarf": "a:darkirondwarf", "Mechagnome": "a:mechagnome",
    "Nightborne": "a:nightborne", "Highmountain Tauren": "a:highmountaintauren", "Mag'har Orc": "a:magharorc", "Zandalari Troll": "a:zandalaritroll",
    "Vulpera": "a:vulpera", "Kul Tiran": "x:ability_racial_childofthesea", "Dracthyr": "x:ability_racial_wingbuffet" };
  const url = n => `/api/v1/wow/icons/${n}.jpg`;
  const key = c => String(c || "").toUpperCase().replace(/[^A-Z]/g, "");
  return {
    url, specs: c => S[key(c)] || [],
    cls: c => NAMES[key(c)] || (c ? key(c).charAt(0) + key(c).slice(1).toLowerCase() : ""),
    color: c => ({ MAGE: "#69ccf0", HUNTER: "#abd473", WARRIOR: "#c79c6e", ROGUE: "#fff569", PRIEST: "#ffffff", PALADIN: "#f58cba", DRUID: "#ff7d0a", WARLOCK: "#9482c9", SHAMAN: "#0070de", MONK: "#00ff96", DEATHKNIGHT: "#d54560", DEMONHUNTER: "#a330c9", EVOKER: "#33937f" }[key(c)] || "#8a939e"),
    clsIcon: c => key(c) ? url("classicon_" + key(c).toLowerCase()) : "",
    specIcon: (c, s) => { const x = (S[key(c)] || []).find(p => p[0] === s); return x ? url(x[1]) : ""; },
    raceIcon: (race, gender, c) => {
      const g = gender === "female" ? "female" : "male", r = race === "Pandaren" && g === "male" ? "x:pandarenracial_quiveringpain" : RACE[race];
      if (!r) return key(c) ? url("classicon_" + key(c).toLowerCase()) : "";
      const [t, n] = r.split(":");
      return url(t === "c" ? `achievement_character_${n}_${g}` : t === "r" ? `race_${n}_${g}` : t === "a" ? `achievement_alliedrace_${n}` : n);
    },
  };
})();
const imgOk = "data-hide-broken";

// Forever portraits use public character media, never account ownership or /played.
const WOWAV = (() => {
  const requests = new Map();
  const safe = s => typeof s === "string" && /^https:\/\/render\.worldofwarcraft\.com\/[^?#]+\.(jpg|png)$/.test(s) && !s.includes("..");
  const image = (c, attrs = "") => {
    const forever = c.game_id === "wow_forever", fallback = forever ? WOW.clsIcon(c.class) : WOW.raceIcon(c.race, c.gender, c.class);
    const src = safe(c.avatar_src) ? c.avatar_src : fallback;
    return `<img src="${esc(src)}" alt="" ${attrs} ${imgOk} data-wow-avatar="${esc(c.id || "")}"${src !== fallback ? ` data-wow-fallback="${esc(fallback)}"` : ""}>`;
  };
  const fill = (root, handle) => {
    if (!handle) return;
    const images = $$("img[data-wow-avatar]", root).filter(im => !im.dataset.wowLoaded);
    // Bound parallel requests on large galleries and deduplicate across surfaces.
    let next = 0;
    const worker = async () => { while (next < images.length) {
      const im = images[next++], id = im.dataset.wowAvatar; im.dataset.wowLoaded = "1";
      if (!id || im.hasAttribute("data-wow-fallback")) continue;
      const path = `/users/${encodeURIComponent(handle)}/wow/${encodeURIComponent(id)}/avatar`;
      if (!requests.has(path)) { if (requests.size >= 256) requests.clear(); requests.set(path, api(path).catch(() => null)); }
      const data = await requests.get(path);
      if (im.isConnected && data && safe(data.avatar_src)) { im.setAttribute("data-wow-fallback", im.getAttribute("src")); im.style.visibility = ""; im.src = data.avatar_src; }
    } };
    return Promise.all(Array.from({length: Math.min(6, images.length)}, worker));
  };
  return {image, fill};
})();

/* ---------- /connect/battlenet: the Battle.net account, verified WoW characters, spec picks, hide toggles ---------- */
pages.bnet = () => wowManager($("#bn"));
async function wowManager(el) {
  if (!el) return;
  if (!token()) { location.href = "/login?next=" + encodeURIComponent(location.pathname + location.search + location.hash); return; }
  const embedded = el.dataset.embed === "1";
  const Hx = embedded ? "h3" : "h2";
  const Sec = embedded ? "bn-sec" : "panel bn-box";
  const b = BRAND.bnet, logo = s => `<svg viewBox="0 0 24 24" width="${s}" height="${s}" fill="${b[1]}" aria-hidden="true"><path d="${b[2]}"/></svg>`;
  let s;
  try { s = await api("/me/bnet"); } catch (x) { el.innerHTML = `<p class="empty" style="padding:30px 0">${esc(x.message)}</p>`; return; }
  const ago = iso => { const m = Math.round((Date.now() - new Date(iso)) / 60000); return m < 1 ? "just now" : m < 60 ? plural(m, "minute") + " ago" : m < 1440 ? plural(Math.round(m / 60), "hour") + " ago" : plural(Math.round(m / 1440), "day") + " ago"; };
  const show = s.profile_show === "wow" || s.profile_show === "wow_forever" || s.profile_show === "none" ? s.profile_show : "both";
  const def = s.default_flavour === "wow_forever" ? "wow_forever" : "wow";
  const handle = (me() || {}).handle || "";
  const flavSeg = `<div class="bn-def"><span class="bn-k">Show on profile</span><div class="seg" role="radiogroup" aria-label="Show on profile"><button type="button" data-show="wow" aria-pressed="${show === "wow"}">Retail only</button><button type="button" data-show="wow_forever" aria-pressed="${show === "wow_forever"}">Forever only</button><button type="button" data-show="both" aria-pressed="${show === "both"}">Both</button><button type="button" data-show="none" aria-pressed="${show === "none"}" title="Hides WoW from your profile.">None</button></div><div data-opener ${show === "both" ? "" : "hidden"}><span class="bn-k">Profile opens on</span><div class="seg" role="radiogroup" aria-label="Profile opens on"><button type="button" data-def="wow" aria-pressed="${def === "wow"}">Retail</button><button type="button" data-def="wow_forever" aria-pressed="${def === "wow_forever"}">Forever</button></div></div></div>`;
  const head = s.linked
    ? `<div class="bn-acct"><span class="bn-av">${logo(26)}</span><div><div class="bn-nm">${esc(s.battletag)} ${s.needs_reconnect ? `<span class="srbadge">Reconnect</span>` : `<span class="vbadge">Verified</span>`}</div>
        <div class="sub">${[s.linked_at ? "Linked " + fullDate.format(new Date(s.linked_at)) : "", s.regions.length ? s.regions.map(r => r.toUpperCase()).join(", ") : "", s.last_verified ? "checked " + ago(s.last_verified) : ""].filter(Boolean).join(" · ")}</div></div>
        <div class="bn-acts"><a class="btn" href="/connect/battlenet/verify">Check account</a><button class="btn bn-unlink" type="button" data-unlink>Unlink</button></div></div>`
    : `<div class="bn-acct"><span class="bn-av">${logo(26)}</span><div><div class="bn-nm">Not linked</div><div class="sub">Link Battle.net to verify your characters.</div></div>
        <div class="bn-acts"><button class="btn" type="button" data-link>Link Battle.net</button></div></div>`;
  el.innerHTML = `<section class="${Sec}"><${Hx}>${htab("Battle.net")}</${Hx}><div data-msg></div>${head}</section>
    <section class="${Sec}"><${Hx}>${htab("Profile page display", handle ? `<a class="bn-view" href="/u/${encodeURIComponent(handle)}">View profile</a>` : "")}</${Hx}>
      ${flavSeg}${s.linked ? `<div data-feat></div>` : ""}</section>
    <section class="${Sec} wow-version-control"><div class="seg wow-version-switch" data-tabs role="tablist" aria-label="Character version"></div></section>
    <section class="${Sec}"><${Hx}>${htab("Add characters")}</${Hx}>
      <div class="bn-addblock"><div data-addbox></div><div class="bn-upload"><div><b>Upload /played</b><p class="sub">From the Fraglink /played addon.</p></div><div class="bn-upload-actions"><a class="btn" data-upload href="/connect/wow?version=${def === "wow_forever" ? "forever" : "retail"}">Upload ${def === "wow_forever" ? "Forever" : "Retail"} /played</a><a class="sub" href="https://www.curseforge.com/wow/addons/fraglink-played" target="_blank" rel="noopener">Get the addon</a></div></div></div></section>
    <section class="${Sec}"><${Hx}>${htab("Your characters")}</${Hx}>
      <div class="bn-tools"><input type="search" data-q placeholder="Search" aria-label="Search name or realm" maxlength="64">
        <select data-sort aria-label="Sort"><option value="hours">Hours</option><option value="level">Level</option><option value="name">Name</option><option value="realm">Realm</option></select>
        <select data-class aria-label="Class"><option value="">Class</option></select>
        <select data-vis aria-label="Shown or hidden"><option value="">Shown and hidden</option><option value="shown">Shown</option><option value="hidden">Hidden</option></select>
        <label class="bn-sw"><span>Hide all</span><input type="checkbox" data-hideall ${s.hide_all ? "checked" : ""}><i class="bn-tg"></i></label></div>
      <div class="bn-headrow" aria-hidden="true"><span></span><span>Name</span><span class="c-realm">Realm</span><span class="c-cls">Level / class</span><span class="c-hrs">Hours</span><span class="c-imp">Imported</span><span></span></div>
      <div data-list><p class="empty bn-empty">Loading…</p></div>
      <div class="bn-more"><span class="sub" data-cnt></span><button class="btn" type="button" data-more hidden>Show more</button></div></section>
    <section class="${Sec}" data-review hidden><${Hx}>${htab("Held for review")}</${Hx}><div class="bn-review" data-rev></div></section>`;
  const msgBox = $("[data-msg]", el), list = $("[data-list]", el), more = $("[data-more]", el), cnt = $("[data-cnt]", el);
  const st = { q: "", sort: "hours", class: "", vis: "", items: [], data: null, seq: 0, game: def, extra: "" };
  const regions = `<select name="region" aria-label="Region"><option value="us">US</option><option value="eu">EU</option><option value="kr">KR</option><option value="tw">TW</option></select>`;
  const addForm = game => game === "wow_forever"
    ? `<form class="bn-add" data-addchar>${regions}<input name="first" placeholder="First name" aria-label="First name" required maxlength="32"><input name="surname" placeholder="Surname" aria-label="Surname" required maxlength="32"><button class="btn" type="submit">Add character</button></form>`
    : `<form class="bn-add" data-addchar>${regions}<input name="realm" placeholder="Realm" aria-label="Realm" required maxlength="64"><input name="name" placeholder="Name" aria-label="Character name" required maxlength="24"><button class="btn" type="submit">Add character</button></form>`;
  const row = c => {
    const hid = c.hidden, specs = WOW.specs(c.class);
    const was = [c.former_name && c.former_name.toLowerCase() !== c.name.toLowerCase() ? c.former_name : "", c.former_realm && c.former_realm !== c.realm ? c.former_realm : ""].filter(Boolean).join(" · ");
    const cls = [Number(c.level) > 0 ? "Level " + c.level : "", WOW.cls(c.class)].filter(Boolean).join(" ");
    const imp = c.played_min > 0 && c.uploaded_at ? ago(c.uploaded_at) : "—";
    return `<div class="bn-row${hid ? " hid" : ""}" data-id="${c.id}">${WOWAV.image(c)}
      <div class="bn-nm">${esc(c.name)}${factionCrest(c.faction)}${c.verified ? `<span class="bn-tick" title="On the linked Battle.net account">✓</span>` : ""}${was ? `<div class="sub">formerly ${esc(was)}</div>` : ""}</div>
      <div class="c-realm sub">${wowRealm(c) ? esc(wowRealm(c)) + " " : ""}${esc((c.region || "").toUpperCase())}</div>
      <div class="c-cls">${esc(cls || "—")}</div>
      <div class="c-hrs num">${hours(c.played_min, { zero: true })}</div>
      <div class="c-imp sub">${imp}</div>
      <div class="bn-menu"><button type="button" class="bn-morebtn" data-menu aria-label="Actions for ${esc(c.name)}">···</button><div class="bn-pop" hidden>
        <label class="bn-sw"><span>${hid ? "Hidden" : "Shown"}</span><input type="checkbox" data-hide ${hid ? "" : "checked"} ${st.data && st.data.hide_all ? "disabled" : ""}><i class="bn-tg"></i></label>
        ${["wow", "wow_forever"].includes(c.game_id) ? `<label class="bn-sw"><span>Guild</span><input type="checkbox" data-guild ${c.show_guild ? "checked" : ""}><i class="bn-tg"></i></label>` : ""}
        ${specs.length ? `<div class="bn-specs" role="group" aria-label="Spec">${specs.map(p => `<button type="button" class="${p[0] === c.spec ? "on" : ""}" data-spec="${esc(p[0])}">${esc(p[0])}</button>`).join("")}</div>` : ""}
      </div></div></div>`;
  };
  const render = () => {
    const d = st.data, label = { wow: "Retail", wow_forever: "Forever" };
    $("[data-tabs]", el).innerHTML = ["wow", "wow_forever"].map(id => `<button type="button" role="tab" data-tab="${id}" aria-selected="${id === st.game}" class="${id === st.game ? "on" : ""}">${label[id]}</button>`).join("");
    $("[data-addbox]", el).innerHTML = addForm(st.game);
    const up = $("[data-upload]", el); if (up) { up.href = "/connect/wow?version=" + (st.game === "wow_forever" ? "forever" : "retail"); up.textContent = "Upload " + (st.game === "wow_forever" ? "Forever" : "Retail") + " /played"; }
    const filtered = d && d.matched === 0 && (st.q || st.class || st.vis);
    list.innerHTML = st.items.length ? st.items.map(row).join("")
      : `<p class="empty bn-empty">${filtered ? "No characters match." : "No characters yet. Add one above, or upload a /played file."}</p>`;
    WOWAV.fill(list, (me() || {}).handle);
    cnt.textContent = d && d.matched ? plural(d.matched, "character") : "";
    const left = d ? d.matched - st.items.length : 0;
    more.hidden = left <= 0; more.textContent = "Show more";
  };
  const load = async append => {
    const seq = ++st.seq, p = new URLSearchParams({ q: st.q, sort: st.sort, class: st.class, vis: st.vis, game: st.game, offset: append ? st.items.length : 0, limit: 25 });
    let d; try { d = await api("/me/wow/list?" + p); } catch (x) { if (seq === st.seq) showErr(msgBox, x); return; }
    if (seq !== st.seq) return;
    if (!st.data) { const cs = $("[data-class]", el); d.classes.slice().sort((a, b) => WOW.cls(a).localeCompare(WOW.cls(b))).forEach(c => cs.insertAdjacentHTML("beforeend", `<option value="${esc(c)}">${esc(WOW.cls(c))}</option>`)); }
    st.data = d; st.items = append ? st.items.concat(d.items) : d.items; render();
  };
  let tq; $("[data-q]", el).oninput = e => { clearTimeout(tq); tq = setTimeout(() => { st.q = e.target.value.trim(); load(false); }, 250); };
  [["sort", "[data-sort]"], ["class", "[data-class]"], ["vis", "[data-vis]"]].forEach(([k, sel]) => { $(sel, el).onchange = e => { st[k] = e.target.value; load(false); }; });
  more.onclick = () => load(true);
  $("[data-hideall]", el).onchange = async e => {
    const on = e.target.checked; e.target.disabled = true;
    try { await api("/me/wow/hide_all", { method: "POST", body: { hide_all: on } }); await load(false); }
    catch (x) { e.target.checked = !on; showErr(msgBox, x); } finally { e.target.disabled = false; }
  };
  list.addEventListener("change", async e => {
    const gb = e.target.closest("[data-guild]");
    if (gb) { const c = st.items.find(x => x.id === gb.closest(".bn-row").dataset.id), on = gb.checked; gb.disabled = true;
      try { await api(`/me/wow/${c.id}/guild`, { method: "POST", body: { show_guild: on } }); c.show_guild = on; }
      catch (x) { gb.checked = !on; showErr(msgBox, x); } finally { gb.disabled = false; } return; }
    const cb = e.target.closest("[data-hide]"); if (!cb) return;
    const r = cb.closest(".bn-row"), c = st.items.find(x => x.id === r.dataset.id), hidden = !cb.checked; cb.disabled = true;
    try { await api("/me/wow/" + c.id, { method: "POST", body: { hidden } }); c.hidden = c.own_hidden = hidden;
      if (hidden) el.dispatchEvent(new CustomEvent("wowhid", { detail: c.id }));
      if (st.vis) await load(false); else { r.outerHTML = row(c); } }
    catch (x) { cb.checked = !cb.checked; showErr(msgBox, x); cb.disabled = false; }
  });
  list.addEventListener("click", async e => {
    const bt = e.target.closest("[data-spec]"); if (!bt) return;
    const r = bt.closest(".bn-row"), c = st.items.find(x => x.id === r.dataset.id); bt.disabled = true;
    try { const x = await api(`/me/wow/${c.id}/spec`, { method: "POST", body: { spec: bt.dataset.spec } }); c.spec = x.spec; c.spec_picked = true; r.outerHTML = row(c); }
    catch (x) { bt.disabled = false; showErr(msgBox, x); }
  });
  el.addEventListener("submit", async e => {
    const f = e.target.closest("[data-addchar]"); if (!f) return;
    e.preventDefault();
    const btn = $("button[type=submit]", f); btn.disabled = true;
    try {
      const body = f.surname ? { region: f.region.value, game: "wow_forever", name: (f.first.value.trim() + " " + f.surname.value.trim()).replace(/\s+/g, " ") } : { region: f.region.value, realm: f.realm.value.trim(), name: f.name.value.trim(), game: "wow" };
      const r = await api("/me/wow/armory", { method: "POST", body });
      showOk(msgBox, r.verified ? `${r.name} added.` : `${r.name} added.`);
      if (f.name) f.name.value = "";
      if (f.first) f.first.value = "";
      if (f.surname) f.surname.value = "";
      await load(false);
    } catch (x) { showErr(msgBox, x); }
    finally { btn.disabled = false; }
  });
  el.addEventListener("click", async e => {
    const sh = e.target.closest("[data-show]");
    if (sh) {
      const showTo = sh.dataset.show;
      $$("[data-show]", el).forEach(b => { b.disabled = true; });
      try {
        await api("/me/wow/profile_show", { method: "POST", body: { show: showTo } });
        $$("[data-show]", el).forEach(b => b.setAttribute("aria-pressed", b === sh ? "true" : "false"));
        const opener = $("[data-opener]", el); if (opener) opener.hidden = showTo !== "both";
        if (el._feat) el._feat();
      } catch (x) { showErr(msgBox, x); }
      finally { $$("[data-show]", el).forEach(b => { b.disabled = false; }); }
      return;
    }
    const df = e.target.closest("[data-def]");
    if (df) {
      const flavour = df.dataset.def;
      $$("[data-def]", el).forEach(b => { b.disabled = true; });
      try {
        await api("/me/wow/default_flavour", { method: "POST", body: { flavour } });
        $$("[data-def]", el).forEach(b => b.setAttribute("aria-pressed", b === df ? "true" : "false"));
      } catch (x) { showErr(msgBox, x); }
      finally { $$("[data-def]", el).forEach(b => { b.disabled = false; }); }
      return;
    }
    const tab = e.target.closest("[data-tab]");
    if (tab) { st.game = tab.dataset.tab; load(false); return; }
    const menuBtn = e.target.closest("[data-menu]");
    if (menuBtn) {
      const pop = menuBtn.nextElementSibling;
      $$(".bn-pop", el).forEach(p => { if (p !== pop) p.hidden = true; });
      pop.hidden = !pop.hidden;
      return;
    }
    if (!e.target.closest(".bn-pop")) $$(".bn-pop", el).forEach(p => p.hidden = true);
    const t = e.target.closest("[data-unlink],[data-link]"); if (!t) return;
    try {
      if (t.matches("[data-link]")) { t.disabled = true; const r = await api("/connect/bnet/start", { method: "POST" }); location.href = r.url; return; }
      if (!confirm("Unlink Battle.net? You can link it again later.")) return;
      t.disabled = true; await api("/connect/bnet", { method: "DELETE" }); location.reload();
    } catch (x) { t.disabled = false; showErr(msgBox, x); }
  });
  load(false);
  api("/me/wow/review").then(d => {
    const box = $("[data-review]", el); if (!box || !d.items || !d.items.length) return;
    $("[data-rev]", box).innerHTML = d.items.map(i => `<div class="sub" style="padding:4px 0"><b>${esc(i.detail || i.reason)}</b></div>`).join("");
    box.hidden = false;
  }).catch(() => {});
  // Featured top 3 per WoW version: search picker (fine with 1000+ characters), up/down, remove
  const fbox = $("[data-feat]", el);
  if (fbox) {
    let F; try { F = await api("/me/wow/featured"); } catch (x) { fbox.innerHTML = `<p class="empty">${esc(x.message)}</p>`; return; }
    const lbl = c => esc(c.name);
    const shownGames = () => {
      const on = $("[data-show][aria-pressed=true]", el);
      const which = on ? on.dataset.show : show;
      if (which === "wow") return [["wow", "Retail"]];
      if (which === "wow_forever") return [["wow_forever", "Forever"]];
      return [["wow", "Retail"], ["wow_forever", "Forever"]];
    };
    const draw = () => { fbox.innerHTML = `<div class="bn-feat"><span class="bn-k">First on profile</span>${shownGames().map(([g, nm]) => `<div class="bn-featrow" data-g="${g}"><span class="bn-k">${nm}</span><span class="bn-featlist">${(F[g] || []).map((c, i) => `<span data-i="${i}">${lbl(c)} <button type="button" data-up ${i ? "" : "disabled"}>Up</button><button type="button" data-dn ${i < F[g].length - 1 ? "" : "disabled"}>Down</button><button type="button" data-rm>Remove</button></span>`).join("") || `<span class="sub">Most played</span>`}</span>${(F[g] || []).length < 3 ? `<input type="search" data-fq placeholder="Search" aria-label="Search a ${nm} character to show first" maxlength="64"><div data-fr></div>` : ""}</div>`).join("")}</div>`; };
    const save = async (g, next) => {
      try { await api("/me/wow/featured", { method: "POST", body: { game_id: g, ids: next.map(c => c.id) } }); F[g] = next; draw(); }
      catch (x) { showErr(msgBox, x); }
    };
    draw();
    el._feat = draw;
    el.addEventListener("wowhid", e => { ["wow", "wow_forever"].forEach(g => { if (F[g]) F[g] = F[g].filter(c => c.id !== e.detail); }); draw(); });
    let tf;
    fbox.addEventListener("input", e => {
      const q = e.target.closest("[data-fq]"); if (!q) return;
      const box = q.closest("[data-g]"), g = box.dataset.g, out = $("[data-fr]", box);
      clearTimeout(tf); tf = setTimeout(async () => {
        if (!q.value.trim()) { out.innerHTML = ""; return; }
        const p = new URLSearchParams({ q: q.value.trim(), vis: "shown", sort: "hours", limit: 50 });
        let d; try { d = await api("/me/wow/list?" + p); } catch (x) { showErr(msgBox, x); return; }
        const have = new Set(F[g].map(c => c.id)), hits = d.items.filter(c => c.game_id === g && !have.has(c.id)).slice(0, 8);
        out._hits = hits;
        out.innerHTML = hits.length ? hits.map((c, i) => `<button class="btn sm" type="button" data-add="${i}" style="display:block;margin:4px 0;text-align:left">${lbl(c)}</button>`).join("") : `<p class="sub">No shown characters match.</p>`;
      }, 250);
    });
    fbox.addEventListener("click", e => {
      const b = e.target.closest("button"); if (!b) return;
      const box = b.closest("[data-g]"), g = box.dataset.g, cur = F[g].slice();
      if (b.matches("[data-add]")) { const c = $("[data-fr]", box)._hits[+b.dataset.add]; return save(g, cur.concat([c]).slice(0, 3)); }
      const i = +b.closest("[data-i]").dataset.i;
      if (b.matches("[data-rm]")) cur.splice(i, 1);
      else { const j = b.matches("[data-up]") ? i - 1 : i + 1; [cur[i], cur[j]] = [cur[j], cur[i]]; }
      save(g, cur);
    });
  }
};

pages.bnetverify = async () => {
  const el = $("#bv");
  if (!token()) { location.href = "/login?next=" + encodeURIComponent(location.pathname); return; }
  const b = BRAND.bnet, logo = `<svg viewBox="0 0 24 24" width="34" height="34" fill="${b[1]}" aria-hidden="true"><path d="${b[2]}"/></svg>`;
  const STEPS = [["connect", "Connecting to Battle.net"], ["fetch", "Fetching your characters"], ["match", "Matching /played data"], ["sig", "Checking signatures"]];
  el.innerHTML = `<div class="bv-head"><span class="bv-shield">${logo}<i class="bv-lock">🔒</i></span><div><h2>Verify WoW characters</h2>
    <p class="sub">Checks which characters are on the Battle.net account you linked.</p></div></div>
    <ol class="bv-steps">${STEPS.map(([k, t]) => `<li data-s="${k}"><span class="bv-ic"></span><b>${t}</b><small></small></li>`).join("")}</ol>
    <div data-res></div><div data-act class="bv-act"></div>`;
  const step = (k, state, note) => { const li = $(`[data-s="${k}"]`, el); li.className = state; if (note != null) $("small", li).textContent = note; };
  const act = $("[data-act]", el), res = $("[data-res]", el);
  const fail = (k, x) => { step(k, "bad", x.message || String(x)); act.innerHTML = `<button class="btn blue" type="button" data-again>Try again</button> <a class="btn" href="/connect/battlenet">Back to Battle.net</a>`; };
  const reconnect = (why) => {
    step("connect", "bad", why);
    act.innerHTML = `<button class="btn blue" type="button" data-go>${logo.replace(/34/g, "16")} Connect Battle.net</button><p class="sub">You'll sign in on Battle.net's own page and allow “World of Warcraft profile”. Fraglink never sees your password.</p>`;
  };
  act.onclick = async e => {
    if (e.target.closest("[data-again]")) { location.href = location.pathname; return; }
    const g = e.target.closest("[data-go]"); if (!g) return; g.disabled = true;
    try { const r = await api("/connect/bnet/start", { method: "POST" }); location.href = r.url; } catch (x) { g.disabled = false; fail("connect", x); }
  };
  // 1. a fresh Battle.net sign-in (with wow.profile) leaves a short-lived token for this
  step("connect", "run");
  let f;
  try { f = await api("/wow/verify/fetch", { method: "POST" }); } catch (x) { return fail("connect", x); }
  if (f.need_connect) return reconnect(new URLSearchParams(location.search).get("connected") ? "Battle.net didn't grant access to your WoW characters." : "Sign in to Battle.net to start.");
  history.replaceState(null, "", location.pathname);
  step("connect", "ok", "Connected");
  // 2. the character list came back with the fetch call
  step("fetch", "ok", `${f.characters} character${f.characters === 1 ? "" : "s"} on your account`);
  // 3. match against the uploaded /played entries
  step("match", "run");
  let m;
  try { m = await api("/wow/verify/match", { method: "POST" }); } catch (x) { return fail("match", x); }
  step("match", "ok", m.uploaded ? `${m.verified} of ${m.uploaded} uploaded characters matched` : "No /played data yet. Install the Fraglink /played addon from CurseForge (curseforge.com/projects/1766775).");
  // 4. signatures
  step("sig", "run");
  let s;
  try { s = await api("/wow/verify/signatures"); } catch (x) { return fail("sig", x); }
  step("sig", s.refused.length ? "warn" : "ok", `${s.signed_ok} signed entr${s.signed_ok === 1 ? "y" : "ies"} valid${s.refused.length ? ` · ${s.refused.length} refused` : ""}`);
  const me_ = await api("/me/wow");
  const R = { wow_checksum: "edited after the game wrote it", wow_battletag: "from a different Battle.net account", wow_old_addon: "addon too old" };
  res.innerHTML = `<h3>Results</h3><ul class="bv-res">${me_.characters.map(c => `<li><span class="${c.verified ? "vbadge" : "srbadge"}">${c.verified ? "✓ Verified" : "◆ Not verified, not counted"}</span>
      <b>${esc(c.name)}</b> <span class="sub">${[wowRealm(c), (c.region || "").toUpperCase(), c.game_id === "wow_forever" ? "Forever" : ""].filter(Boolean).map(esc).join(" · ")} · ${c.played_min > 0 && c.played_min < 60 ? Math.round(c.played_min) + " min" : Math.floor(c.played_min / 60) + "h"}</span></li>`).join("") || `<li class="sub">No characters uploaded yet.</li>`}
    ${s.refused.map(r => `<li><span class="badbadge">✕ Refused</span> <b>${esc(r.character)}</b> <span class="sub">${esc(R[r.reason] || r.reason)}</span></li>`).join("")}</ul>
    <p class="sub">Verified means the character is on your linked Battle.net account.</p>`;
  act.innerHTML = `<a class="btn" href="/connect/battlenet">Done</a>`;
};

/* ---------- Home V4.2 (signed out: hero + carousel; signed in: your week + friends) ----------
   Your hours, the daily bars, the per-game rows and the friends leaderboard all come from one
   server call (/home/week), so they always use the same 7 days and time zone and add up. */
const tFmt = new Intl.DateTimeFormat("en-AU", { hour: "numeric", minute: "2-digit", timeZone: ZONE });
const h1 = t => (Math.max(0, t || 0) / 10).toFixed(1) + " h";
const hm = s => { s = Math.max(0, Math.round(s || 0)); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60); return h ? `${h}h${m ? " " + String(m).padStart(2, "0") + "m" : ""}` : `${Math.max(1, m)}m`; };
const ago42 = iso => { const d = dayLabel(iso); return `${d === "Today" || d === "Yesterday" ? d.toLowerCase() : d}, ${tFmt.format(new Date(iso))}`; };
/* Bar tooltip: pinned to the bar (not the mouse), kept inside the chart box so it never covers the
   panel heading or spills out of the chart; hover, keyboard focus and tap all show it. */
function wkTips(wk) {
  const place = d => { const t = d.querySelector(".tip"), b = d.querySelector("i"); if (!t || !b) return;
    const W = wk.clientWidth, tw = t.offsetWidth, th = t.offsetHeight, x = d.offsetLeft + d.offsetWidth / 2 - tw / 2;
    t.style.left = Math.round(Math.max(0, Math.min(W - tw, x))) + "px";
    t.style.top = Math.round(Math.max(0, b.offsetTop - th - 4)) + "px"; };
  $$(".d", wk).forEach(d => { d.addEventListener("mouseenter", () => place(d)); d.addEventListener("focus", () => place(d));
    d.addEventListener("click", () => { const on = !d.classList.contains("tipon"); $$(".d.tipon", wk).forEach(x => x.classList.remove("tipon")); if (on) { place(d); d.classList.add("tipon"); } }); });
}
/* One listener for the page: the chart is redrawn while the page stays open. */
document.addEventListener("click", e => { if (!e.target.closest("#wk42")) $$("#wk42 .d.tipon").forEach(x => x.classList.remove("tipon")); });
async function loadPoll42() {
  const box = document.getElementById("poll42"); if (!box) return;
  let d; try { d = await api("/poll"); } catch (e) { d = null; }
  const p = d && d.poll, sec = box.closest(".f2p");
  if (!p) { sec.remove(); const two = $("#h42-two"); if (two && two.children.length === 1) two.classList.add("one"); return; }
  const can = d.signed_in && !p.closed;
  box.innerHTML = `<b class="q">${esc(p.question)}</b>${p.options.map(o => `<div class="opt"><label><input type="radio" name="fp" value="${o.id}" ${p.my_vote === o.id ? "checked" : ""} ${can ? "" : "disabled"}> ${esc(o.label)}</label><div class="bar"><i style="width:${o.pct}%"></i></div><span>${o.pct}%</span></div>`).join("")}
    <div class="go">${can ? `<a href="#" id="fp-vote">${p.my_vote ? "Change vote" : "Vote"}</a>` : p.closed ? `<span class="dimt">Poll closed</span>` : `<a href="/login?next=/">Sign in to vote</a>`}</div>`;
  const vb = document.getElementById("fp-vote");
  if (vb) vb.onclick = async e => { e.preventDefault();
    const c = box.querySelector("input[name=fp]:checked"); if (!c || vb.dataset.busy) return; vb.dataset.busy = 1;
    try { await api("/poll/vote", { method: "POST", body: { option_id: Number(c.value) } }); loadPoll42(); } catch (x) { delete vb.dataset.busy; alert(x.message); } };
}
/* Home: Friends' activity shows 5 rows; with two columns, up to 10, as many as end level with
   the right column (Friends online + leaderboard). The panel itself stretches to the bottom. */
function fitAct42() {
  const p = document.querySelector("#h42-in .hub .o3"); if (!p) return;
  const rows = $$(".feed > .act", p), days = $$(".feed .day", p), L = p.parentElement, R = L.nextElementSibling;
  const hideKids = () => $$(".feed > .kids", p).forEach(k => {
    const btn = k.previousElementSibling;
    k.hidden = !btn || btn.hidden || !btn.classList.contains("open");
  });
  const sync = () => { days.forEach(d => { let n = d.nextElementSibling, any = false;
      while (n && !n.classList.contains("day")) { if (!n.hidden && !n.classList.contains("kids")) { any = true; break; } n = n.nextElementSibling; }
      d.hidden = !any; });
    hideKids();
    const vis = rows.filter(r => !r.hidden); rows.forEach(r => r.classList.toggle("lv", r === vis[vis.length - 1])); };
  rows.forEach((r, i) => { r.hidden = i >= 5; });
  const two = R && R.lastElementChild && getComputedStyle(L).display === "flex";
  if (two) { p.style.flex = "none";
    const end = R.lastElementChild.getBoundingClientRect().bottom;
    for (let i = 5; i < rows.length; i++) { rows[i].hidden = false; sync();
      if (p.getBoundingClientRect().bottom > end + 0.5) { rows[i].hidden = true; break; } }
    p.style.flex = ""; }
  sync();
}
const lastSeen42 = iso => {
  if (!iso) return "Offline";
  const d = dayLabel(iso), diff = Math.round(dayNo(dayKey(Date.now())) - dayNo(dayKey(iso)));
  if (d === "Today") {
    const mins = Math.max(0, Math.round((Date.now() - new Date(iso)) / 60000));
    if (mins < 2) return "Last seen just now";
    if (mins < 60) return `Last seen ${mins} minutes ago`;
    return "Last seen today";
  }
  if (d === "Yesterday") return "Last seen Yesterday";
  if (diff > 1 && diff < 7) return `Last seen ${diff} days ago`;
  return `Last seen ${d}`;
};
function groupHomeFeed(items) {
  const live = [], groups = [], map = new Map();
  (items || []).forEach(i => {
    if (i.kind === "playing") { live.push(i); return; }
    const key = `${i.handle}|${i.game_id || ""}|${i.day || dayKey(i.at)}`;
    const cur = map.get(key);
    if (!cur) { const g = { ...i, parts: [i], duration_s: i.duration_s || 0 }; map.set(key, g); groups.push(g); }
    else { cur.parts.push(i); cur.duration_s += i.duration_s || 0; if (new Date(i.at) > new Date(cur.at)) cur.at = i.at; }
  });
  return { live, groups };
}
/* "Your week" with no hours: say what to do next. "never" (no desktop app yet), "closed" (not
   running) or "idle" (running, nothing played). If the app state didn't load, the plain line
   shows, so nobody with the app is told to download it. */
function weekEmptyNote(wk, h) {
  const client = (wk && wk.client) || (h && h.me && h.me.client) || null;
  const state = (client && client.state) || "";
  if (state === "connected" || state === "tracking") return "Play a supported game to start tracking.";
  if (state === "not_connected") {
    if (client.known || client.version) return "Fraglink isn't running, so nothing is being tracked.<br>Open Fraglink from your Start menu or tray.";
    if (client.known === false) return `Install the app and your hours will show up here. <a href="/download">Download Fraglink</a>`;
  }
  return "No games tracked in the past 7 days";
}
/* The "Your week" panel body, so it can be redrawn while the page stays open. */
function yourWeekHtml(u, h, wk, mineP) {
  const nm = esc(u.display_name || u.handle);
  const gname = (id, n) => isUnlisted(id) ? "a game" : gameLink(id, n);
  const mx = Math.max(0, ...wk.days.map(d => d.seconds));
  const bars = wk.days.map(d => { const day = `${d.label}${d.today ? " (today)" : ""}`;
    return `<div class="d" tabindex="0" data-day="${esc(day)}"><span class="tip">${esc(day)} · <small>${d.seconds ? `${h1(d.tenths)} (${d.hm})` : "no games"}</small></span>${d.tenths ? `<b>${(d.tenths / 10).toFixed(1)}</b>` : `<b></b>`}${d.seconds ? `<i style="height:${Math.max(2, Math.round(d.seconds / mx * 52))}px"></i>` : `<i class="z"></i>`}${esc(d.dow)}</div>`; }).join("");
  const pres = mineP && mineP.presence;
  const line = presenceLine(pres);
  const prevH = ((wk.prev_tenths || 0) / 10).toFixed(1);
  const cmp = wk.wow_pct == null
    ? ((wk.seconds || 0) || (wk.prev_seconds || 0) ? `vs previous 7 days (${prevH} hrs)` : "")
    : `<b>${wk.wow_pct > 0 ? "+" : ""}${wk.wow_pct}%</b> vs previous 7 days (${prevH} hrs)`;
  const topG = (wk.games || []).slice().sort((a, b) => b.seconds - a.seconds).slice(0, 3);
  const topMax = (topG[0] && topG[0].seconds) || 1;
  const most = topG.length ? topG.map(g => `<div class="row">${iconLink(g.game_id, g.name)}<b>${gname(g.game_id, g.name)}</b><span class="n">${h1(g.tenths)}</span><span class="bar"><i style="width:${Math.max(4, Math.round(g.seconds / topMax * 100))}%"></i></span></div>`).join("") : `<div class="empty">Nothing played in the past 7 days</div>`;
  const bg = (wk.top_game && wk.top_game.game_id) || (mineP && mineP.games && mineP.games[0] && mineP.games[0].game_id) || "";
  return `<div class="yw"><div class="yw-bg"${bg ? ` style="background-image:url(${gartUrl(bg)})"` : ""}></div><div class="yw-in">
        <div class="yw-col"><div class="yw-who">${avatar((mineP && mineP.avatar) || u.avatar, 42)}<div class="wm-tx"><div><b>${nm}</b> <small>@${esc(u.handle)}</small></div>
          <div class="yw-st" title="${esc(line.title)}"><span class="status">${presenceMark(line, pres)}${line.html}</span></div></div></div>
          <div class="yw-hrs">${(Math.max(0, wk.tenths || 0) / 10).toFixed(1)}<span>hrs, past 7 days</span></div>
          ${cmp ? `<div class="yw-cmp">${cmp}</div>` : ""}
          ${wk.label ? `<div class="yw-range">Past 7 days · ${esc(wk.label)}</div>` : ""}</div>
        <div class="yw-col"><div class="k">Hours per day</div><div class="wk42${wk.seconds ? "" : " empty"}" id="wk42">${bars}<div class="none">${wk.seconds ? "" : weekEmptyNote(wk, h)}</div></div><div class="yw-hint">Hover a day for details</div></div>
        <div class="yw-col"><div class="k">Most played, past 7 days</div><div class="mpw">${most}</div></div>
      </div></div>`;
}
/* Keeps the card current while the page stays open: once a minute while visible, on coming
   back to the tab and on live friend events. One refresh at a time; a late answer, or one for a
   different sign-in, is dropped. A failed or unchanged refresh leaves the card as it is. */
const WEEK_POLL_MS = 60000, WEEK_EVENT_GAP_MS = 30000, WEEK_HUNG_MS = 30000;
let weekWatchStop = null;
function watchYourWeek(u, h, html) {
  if (weekWatchStop) weekWatchStop();
  const owner = token();
  let shown = html, seq = 0, busySince = 0, lastStart = Date.now(), timer = 0, stopped = false;
  const stop = () => {
    stopped = true;
    clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisible);
  };
  const current = n => !stopped && n === seq && token() === owner;
  const refresh = async gap => {
    if (stopped) return;
    if (token() !== owner) { stop(); return; }
    const now = Date.now();
    if (document.visibilityState !== "visible" || now - lastStart < gap || (busySince && now - busySince < WEEK_HUNG_MS)) return;
    const n = ++seq;
    lastStart = busySince = now;
    try {
      const [wk, p] = await Promise.all([
        api("/home/week?tz=" + encodeURIComponent(TZ)).catch(() => null),
        api("/users/" + encodeURIComponent(u.handle) + "/profile?limit=8&tz=" + encodeURIComponent(TZ)).catch(() => null)]);
      if (!current(n) || !wk || !wk.days || !p) return;
      await loadIcons([].concat((wk.games || []).map(g => g.game_id), p.presence && p.presence.game_id ? [p.presence.game_id] : []));
      if (!current(n)) return;
      const next = yourWeekHtml(u, h, wk, p);
      const card = $("#h42-in .yw");
      if (!card) { stop(); return; }
      if (next === shown) return;
      const focused = card.contains(document.activeElement) ? document.activeElement.getAttribute("href") : null;
      card.outerHTML = next;
      shown = next;
      const el = $("#wk42"); if (el) wkTips(el);
      const again = focused && $$("#h42-in .yw a").find(x => x.getAttribute("href") === focused);
      if (again) again.focus({ preventScroll: true });
    } finally {
      if (n === seq) busySince = 0;
    }
  };
  const onVisible = () => { refresh(2000); };
  document.addEventListener("visibilitychange", onVisible);
  onFriendsLive(() => { refresh(WEEK_EVENT_GAP_MS); });
  timer = setInterval(() => { refresh(WEEK_EVENT_GAP_MS); }, WEEK_POLL_MS);
  weekWatchStop = stop;
}
/* Signed-in Home with no Your week panel yet (a new account with no hours, or /home/week failed):
   keep checking, and redraw Home once the panel can appear. */
function watchHomeUntilWeek(u, newUser, wk) {
  if (weekWatchStop) weekWatchStop();
  const owner = token();
  let timer = 0, stopped = false, busy = false;
  const stop = () => { stopped = true; clearInterval(timer); document.removeEventListener("visibilitychange", onVisible); };
  const check = async () => {
    if (stopped || busy) return;
    if (token() !== owner || !$("#h42-in")) { stop(); return; }
    if (document.visibilityState !== "visible") return;
    busy = true;
    try {
      const [w, p] = await Promise.all([
        api("/home/week?tz=" + encodeURIComponent(TZ)).catch(() => null),
        newUser ? api("/users/" + encodeURIComponent(u.handle) + "/profile?limit=8&tz=" + encodeURIComponent(TZ)).catch(() => null) : Promise.resolve(null)]);
      if (stopped || token() !== owner || !$("#h42-in")) { stop(); return; }
      const tracked = p && p.overall && p.overall.total_min;
      if (w && (!newUser && !wk || newUser && tracked)) { stop(); pages.home(); }
    } finally { busy = false; }
  };
  const onVisible = () => { check(); };
  document.addEventListener("visibilitychange", onVisible);
  timer = setInterval(check, WEEK_POLL_MS);
  weekWatchStop = stop;
}
/* In a game, online, away, the rest; then by name. Used for the first paint and live updates. */
function homeFriendOrder(list) {
  const rank = f => { const p = f.presence; return !p || p.status === "offline" ? 3 : p.game_name ? 0 : p.status === "away" ? 2 : 1; };
  return (list || []).slice().sort((a, b) => rank(a) - rank(b) || String(a.display_name || a.handle).localeCompare(String(b.display_name || b.handle)));
}
const homeGameIds = list => (list || []).map(f => f.presence && f.presence.game_id);
/* The signed-in home "Friends online" panel. `list` is already in homeFriendOrder. */
function homeFriendsPanel(list, count, any) {
  const prof = f => `/u/${encodeURIComponent(f.handle)}`, nm = f => esc(f.display_name || f.handle);
  const on = list.filter(f => f.presence && f.presence.status !== "offline");
  const off = list.filter(f => !f.presence || f.presence.status === "offline");
  const n = count || on.length;
  const tm = p => { if (!p.game_name || !p.session_started_at) return ""; const sec = (Date.now() - new Date(p.session_started_at)) / 1000; return sec >= 0 && sec <= 86400 ? `<span class="tm" title="Started ${tFmt.format(new Date(p.session_started_at))}">${hm(sec)}</span>` : ""; };
  const rowOf = f => {
    const p = f.presence || { status: "offline" }, name = f.display_name || f.handle;
    if (p.status === "offline") {
      return `<div class="fr off">${homeFriendAvatar(f, name, "offline", "Offline")}<div class="who"><div class="nm"><a href="${prof(f)}" title="${esc(name)}">${nm(f)}</a></div><div class="gm idle">${esc(lastSeen42(p.last_seen))}</div></div></div>`;
    }
    const st = p.game_name ? "playing" : p.status;
    const stLabel = st === "playing" ? "Playing" : st === "away" ? "Away" : "Online";
    let sub;
    if (p.game_name) {
      const game = isUnlisted(p.game_id) ? `<span class="gn">Playing a game</span>` : friendGameHtml(p.game_id, p.game_name);
      const time = tm(p);
      sub = `<div class="gm pl"><span class="line">${game}${time ? `<span class="sep" aria-hidden="true">·</span>${time}` : ""}</span></div>`;
    } else if (listenText(p)) {
      sub = `<div class="gm listen" role="img" aria-label="${esc("Listening to " + listenText(p))}" title="${esc(listenText(p))}">${spotifyIco()}<span class="line">${esc(listenText(p))}</span></div>`;
    } else {
      sub = `<div class="gm idle${st === "away" ? " away" : ""}">${st === "away" ? "Away" : "Online"}</div>`;
    }
    return `<div class="fr">${homeFriendAvatar(f, name, st, stLabel)}<div class="who"><div class="nm"><a href="${prof(f)}" title="${esc(name)}">${nm(f)}</a></div>${sub}</div></div>`;
  };
  const shown = on.concat(off.slice(0, 6));
  const extra = n - on.length;
  const legend = `<div class="fr-leg"><span><i class="dot playing"></i>In game</span><span><i class="dot online"></i>Online</span><span><i class="dot away"></i>Away</span><span><i class="dot offline"></i>Offline</span></div>`;
  const empty = !shown.length ? `<div class="in empty">${any ? "None of your friends are online." : `No friends yet. <a href="/friends">Add someone</a>.`}</div>` : "";
  const moreOff = off.length > 6 ? `<div class="fr"><a href="/friends">All friends »</a></div>` : "";
  return `<section class="panel f2p o1 fr42"><h2>${htab(`Friends online (${n})`, ` <a class="more" href="/friends">All friends »</a>`)}</h2>${legend}${shown.length ? `${shown.map(rowOf).join("")}${extra > 0 ? `<div class="fr"><a href="/friends">+${extra} more »</a></div>` : ""}${moreOff}` : empty}</section>`;
}
pages.home = async () => {
  fillDownload();
  const u = token() ? me() : null;
  if (u) { $("#h42-out").hidden = true; $("#h42-crumb").textContent = "Your Fraglink"; }
  latest().then(async l => { if (!l || !l.version) return; const date = await releaseDate(l); $("#h42-ver").textContent = l.version; $("#h42-date").textContent = date ? " · " + date : ""; $("#h42-rel").hidden = false; }).catch(() => {});
  let h;
  try { h = await api(homePath()); } catch (e) { return; }
  let wk = null, fl = null, act = null, mineP = null, meFull = null;
  if (u) [wk, fl, act, mineP, meFull] = await Promise.all([
    api("/home/week?tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/friends/page?limit=30").catch(() => null),
    api("/friends/activity?per=session&tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/users/" + encodeURIComponent(u.handle) + "/profile?limit=8&tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/me").catch(() => null)]);
  // /home already carries the icon paths for the most played games
  h.most_played.forEach(g => { if (g.game_id && g.icon_path && !(g.game_id in iconCache)) iconCache[g.game_id] = g.icon_path; });
  const ids = h.most_played.map(g => g.game_id);
  if (fl) fl.friends.forEach(f => f.presence && ids.push(f.presence.game_id));
  if (act) act.items.forEach(i => ids.push(i.game_id));
  if (wk) (wk.games || []).forEach(g => ids.push(g.game_id));
  if (h.featured && h.featured.top_games) h.featured.top_games.forEach(g => ids.push(g.game_id));
  if (h.featured && h.featured.presence && h.featured.presence.game_id) ids.push(h.featured.presence.game_id);
  if (mineP && mineP.presence && mineP.presence.game_id) ids.push(mineP.presence.game_id);
  await loadIcons(ids);
  const s = h.stats, prof = n => `/u/${encodeURIComponent(n.handle)}`, nm = n => esc(n.display_name || n.handle);
  const panel = (title, body, more, cls) => `<section class="panel f2p${cls ? " " + cls : ""}"><h2>${htab(title, more || "")}</h2>${body}</section>`;
  const gname = (id, n) => isUnlisted(id) ? "a game" : gameLink(id, n);
  // ---- crumb + community counters (Admin > Site settings: C1 header counters, C2 right-column stats, C4 bar, off)
  const dg = (n, c) => `<span class="d${c ? " " + c : ""}">${nf.format(n).split("").map(ch => /\d/.test(ch) ? `<i>${ch}</i>` : `<i class="c">${esc(ch)}</i>`).join("")}</span>`;
  const cs = h.counts_style || "off";
  const discCrumb = `<a class="crumb-disc" href="${DISCORD}" rel="noopener"><img src="/assets/discord-symbol-white.svg" alt="">Discord</a>`;
  let top = `<div class="crumb"><div class="wrap"><span>You are here: <a href="/">Home</a> » ${u ? "Your Fraglink" : "Welcome to Fraglink"}</span><span class="sp"></span>${discCrumb}${cs === "c1" ? `<span class="odo"><span class="l">Registered<br>players</span>${dg(s.registered)}<span class="l">Online<br>now</span>${dg(s.online, "g")}</span>` : ""}</div></div>`;
  if (cs === "c4") top = `<div class="hbar"><div class="wrap"><span>⚡ <b>${nf.format(s.registered)}</b> registered player${s.registered === 1 ? "" : "s"}</span><span class="on">● <b>${nf.format(s.online)}</b> online now</span><span>🎮 <b>${nf.format(s.in_game)}</b> in game</span></div></div>` + top;
  $("#f2-top").innerHTML = top;
  // ---- signed in: your week + recent games + friends
  if (u) {
    let inner = "", weekHtml = "";
    const newUser = !((h.me && h.me.total_min) || (mineP && mineP.overall && mineP.overall.total_min));
    if (newUser) {
      const linked = (meFull && meFull.linked_accounts) || [];
      const has = p => linked.some(l => l.provider === p && l.verified);
      const art = (h.most_played[0] && h.most_played[0].game_id) || "";
      const client = (h.me && h.me.client) || {};
      const hasApp = client.state === "connected" || client.state === "tracking" || !!client.known || !!client.version;
      inner += `<section class="panel f2p nu"><h2>${htab("Get your hours in", ` <a class="more" href="${prof(u)}">View my profile »</a>`)}</h2>
        <div class="nu-bg"${art ? ` style="background-image:url(${gartUrl(art)})"` : ""}></div>
        <div class="nu-in"><div class="nu-h"><div><h1>Welcome to Fraglink, ${esc(u.display_name || u.handle)}</h1>
          <p>Nothing tracked yet. Any of these will get your profile started.</p></div>
          <p class="slogan-line"><i>Time well played.</i></p></div>
        <div class="grid2">
          <div class="card"><img src="/assets/brand-steam.svg" alt=""><div><b>Import from Steam</b><small>Bring in the hours Steam already has, so your profile isn't empty on day one.</small></div>${has("steam") ? `<button class="btn dl" type="button" data-steam-import>Import hours</button>` : `<a class="btn dl" href="/settings#connections">Import from Steam</a>`}</div>
          <div class="card"><img src="/assets/brand-battlenet.svg" alt=""><div><b>Link Battle.net</b><small>Put your WoW characters and their /played hours on your profile.</small></div>${has("bnet") ? `<a class="btn" href="/connect/battlenet">Open Battle.net</a>` : `<a class="btn" href="/connect/battlenet">Link Battle.net</a>`}</div>
          ${hasApp ? "" : `<div class="card"><svg class="nu-ico" viewBox="0 0 32 32" aria-hidden="true"><rect x="3" y="5" width="26" height="17" rx="2" fill="none" stroke="#9fb2c6" stroke-width="2"/><path d="M12 26h8M16 22v4" fill="none" stroke="#9fb2c6" stroke-width="2" stroke-linecap="round"/></svg><div><b>Download the Windows tray app</b><small>It sits by your clock and tracks every game you play, whichever launcher it's on.</small></div><a class="btn" data-dl href="/download">Download for Windows</a></div>`}
          <div class="card"><svg class="nu-ico" viewBox="0 0 32 32" aria-hidden="true"><rect x="8" y="3" width="16" height="26" rx="2" fill="none" stroke="#9fb2c6" stroke-width="2"/><circle cx="16" cy="24" r="1.4" fill="#9fb2c6"/><path d="M12 8h8M12 12h8M12 16h5" fill="none" stroke="#9fb2c6" stroke-width="1.6" stroke-linecap="round"/></svg><div><b>Add your Gaming Rig <span class="mut">(optional)</span></b><small>Show off your CPU, GPU and setup on your profile.</small></div><a class="btn" href="/settings#rig">Add rig</a></div>
        </div></div></section>`;
    } else if (wk) {
      weekHtml = yourWeekHtml(u, h, wk, mineP);
      inner += panel("Your week", weekHtml);
    }
    // Recent games: the past 7 days' games, most recent first; the rows add up to the hours above.
    let rg = "";
    if (wk && wk.games.length) {
      const g = wk.games, show = g.slice(0, 4), rest = g.slice(4);
      const art = (id, n) => `<span class="a" style="background:${artBg(id, n)}"></span>`;
      const collage = games => {
        const tiles = games.slice(0, 4);
        if (tiles.length <= 1) return tiles[0] ? art(tiles[0].game_id, tiles[0].name) : `<span class="a" style="background:${artGrad("other")}"></span>`;
        const n = tiles.length === 2 ? 2 : 4;
        const cells = [];
        for (let i = 0; i < n; i++) {
          const x = tiles[i];
          cells.push(x ? `<i style="background:${artBg(x.game_id, x.name)}"></i>` : `<i class="ph" style="background:${artGrad("other")}"></i>`);
        }
        return `<span class="a collage n${n}">${cells.join("")}</span>`;
      };
      rg = show.map(x => `<div class="rg">${gameHref(x.game_id, x.name) ? `<a class="glink-art" href="${gameHref(x.game_id, x.name)}">${art(x.game_id, x.name)}</a>` : art(x.game_id, x.name)}<div class="w"><b>${gname(x.game_id, x.name)}</b><small>Last played ${ago42(x.last_played_at)}</small></div><div class="h">${h1(x.tenths)}<small>past 7 days</small></div></div>`).join("");
      if (rest.length) rg += `<div class="rg more">${collage(rest)}<div class="w"><b>${rest.length} other games</b><small>Last played ${ago42(rest[0].last_played_at)}</small></div><div class="h">${h1(rest.reduce((a, x) => a + x.tenths, 0))}<small>past 7 days</small></div></div>`;
    }
    const rgP = rg ? panel("Your recent games", rg, ` <a class="more" href="${prof(u)}">All my games »</a>`, "o2") : "";
    // Friends' activity: live rows first, then completed sessions grouped by friend + game + day.
    let feed = "";
    if (act && act.items.length) {
      const { live, groups } = groupHomeFeed(act.items);
      let last = "", n = 0;
      const cap = 10;
      live.forEach(i => {
        if (n >= cap) return;
        if (last !== "Today") { feed += `<div class="day">Today</div>`; last = "Today"; }
        feed += `<div class="act live">${iconLink(i.game_id, i.game_name, "g")}<span class="who42"><a href="${prof(i)}">${nm(i)}</a> is playing <b>${gname(i.game_id, i.game_name)}</b>${i.started_at ? ` <span class="done">· started ${tFmt.format(new Date(i.started_at))}</span>` : ""}</span><span class="pnow"><i class="sd playing"></i> playing now</span></div>`;
        n++;
      });
      groups.forEach(g => {
        if (n >= cap) return;
        const d = dayLabel(g.day || g.at);
        if (d !== last) { feed += `<div class="day">${d}</div>`; last = d; }
        if (g.parts.length > 1) {
          const id = `grp${n}`;
          feed += `<div class="act grp" role="button" tabindex="0" aria-expanded="false" aria-controls="${id}">${iconLink(g.game_id, g.game_name, "g")}<span class="who42"><a href="${prof(g)}">${nm(g)}</a> played <b>${gname(g.game_id, g.game_name)}</b> for ${hm(g.duration_s)} across ${g.parts.length} sessions</span><span class="cnt">+ ${g.parts.length} sessions</span></div>`;
          feed += `<div class="kids" id="${id}" hidden>${g.parts.map(s => `<div class="act kid">${iconLink(s.game_id, s.game_name, "g")}<span class="who42"><span class="done">for ${hm(s.duration_s)}</span></span><span class="w">${tFmt.format(new Date(s.at))}</span></div>`).join("")}</div>`;
        } else {
          feed += `<div class="act">${iconLink(g.game_id, g.game_name, "g")}<span class="who42"><a href="${prof(g)}">${nm(g)}</a> played <b>${gname(g.game_id, g.game_name)}</b> for ${hm(g.duration_s)}</span><span class="w">${tFmt.format(new Date(g.at))}</span></div>`;
        }
        n++;
      });
    }
    const actP = feed ? panel("Friends' activity", `<div class="feed gfeed">${feed}</div>`, ` <a class="more" href="/friends">View all »</a>`, "o3") : "";
    // Friends online: one continuous list, In-game → Online → Away → Offline.
    let frP = "";
    if (fl) {
      const bd = fl.breakdown || {};
      frP = homeFriendsPanel(homeFriendOrder(fl.friends), (bd.playing || 0) + (bd.online || 0) + (bd.away || 0) || fl.online || 0, fl.all);
    }
    // Friends leaderboard: same week as above; your row is your "Hours this week".
    let lbP = "";
    const ba = (wk && wk.board_all) || [];
    if (wk && (wk.board.some(r => !r.me) || ba.some(r => !r.me))) {
      const top6 = b => { const mi = b.findIndex(r => r.me); let rows = b.slice(0, 6).map((r, i) => [r, i]); if (mi >= 6) rows = rows.slice(0, 5).concat([[b[mi], mi]]); return rows; };
      const trs = (b, f) => top6(b).map(([r, i]) => `<tr class="${r.me ? "me" : ""}"><td class="rk">${i + 1}</td><td><a href="/u/${encodeURIComponent(r.handle)}">${r.me ? "You" : nm(r)}</a></td><td class="n">${f(r)}</td></tr>`).join("");
      const allH = r => r.minutes > 0 && r.minutes < 60 ? "&lt;1 h" : nf.format(Math.round((r.minutes || 0) / 60)) + " h";
      lbP = panel("Friends leaderboard", `<table class="t2"><tbody data-p="week" class="on">${trs(wk.board, r => h1(r.tenths))}</tbody><tbody data-p="all">${trs(ba, allH)}</tbody></table>
        <div class="per on" data-p="week">Hours, past 7 days, ${esc(wk.label)}</div><div class="per" data-p="all">Total hours, as shown on each profile</div>`, `<span class="tabs"><a class="on" data-t="week" role="tab" tabindex="0" aria-selected="true">Past 7 days</a><a data-t="all" role="tab" tabindex="0" aria-selected="false">All time</a></span>`, "o4 lb42"); }
    // If there's nothing for the left column (no recent games, no activity), don't leave a
    // empty grid hole beside the friends column.
    if (newUser) {
      const nFriends = (fl && (fl.all || (fl.friends && fl.friends.length))) || 0;
      const trendMax = (h.most_played[0] && h.most_played[0].minutes) || 1;
      const trendMini = h.most_played.length ? panel("Trending games, past 7 days", `<div class="tr">${h.most_played.slice(0, 4).map((g, i) => `<a class="tile2" href="${gameHref(g.game_id, g.name)}"><div class="art" style="height:132px">${gameArt(g.game_id, g.name)}<span class="rk">#${i + 1}</span><span class="nmx">${esc(g.name)}</span></div><div class="st"><b>${hrsShort(g.minutes)} h</b> past 7 days<span class="hb"><i style="width:${Math.max(2, Math.round(g.minutes / trendMax * 100))}%"></i></span></div></a>`).join("")}</div>`, ` <a class="more" href="/games">All games »</a>`, "strip4") : "";
      const frEmpty = panel(`Friends (${nFriends})`, `<div class="empty-fr">${nFriends ? "You're all set with friends." : `You haven't added any friends yet. Add a few mates to see when they're online and what they're playing.`}<div style="margin-top:8px"><a class="btn dl" href="/friends">Find friends</a> <a class="btn" href="/friends">Invite a friend</a></div><form class="find" style="margin-top:8px" action="/friends"><input class="search" type="search" name="q" placeholder="Search by name or handle" aria-label="Search by name or handle"></form></div>`);
      const yp = panel("Your profile", `<div class="nu-prof"><b>${esc(u.handle)}</b> · <a href="/settings">Edit »</a><div>${(h.me && h.me.total_min) ? hrsShort(h.me.total_min) : 0} hours tracked · ${nFriends} friend${nFriends === 1 ? "" : "s"}</div><div class="mut">Add a bio and avatar »</div></div>`);
      inner += `<div class="hub"><div>${trendMini}</div><div>${frEmpty}${yp}</div></div>`;
    } else if (rgP || actP) inner += `<div class="hub"><div>${rgP}${actP}</div><div>${frP}${lbP}</div></div>`;
    else inner += `<div class="hub solo"><div>${frP}${lbP}</div></div>`;
    $("#h42-in").innerHTML = inner;
    const steamImp = $("[data-steam-import]");
    if (steamImp) steamImp.addEventListener("click", async () => { steamImp.disabled = true; try { await api("/steam/sync", { method: "POST" }); location.reload(); } catch (x) { steamImp.disabled = false; alert(x.message); } });
    fillDownload();
    fitAct42();
    if (!fitAct42.on) { fitAct42.on = 1; let t; addEventListener("resize", () => { clearTimeout(t); t = setTimeout(fitAct42, 120); });
      if (document.fonts) document.fonts.ready.then(fitAct42); }
    const wkEl = $("#wk42"); if (wkEl) wkTips(wkEl);
    if (weekHtml) watchYourWeek(u, h, weekHtml);
    else if (u) watchHomeUntilWeek(u, newUser, wk);
    let friendPaint = 0;
    if (fl) onFriendsLive(async live => {
      const raw = live.list && live.list.friends;
      if (!raw || !$("#h42-in .fr42")) return;
      const list = homeFriendOrder(raw);
      const n = ++friendPaint;
      await loadIcons(homeGameIds(list));
      const el = $("#h42-in .fr42");
      if (n !== friendPaint || !el) return; // a newer update is on its way
      const focused = el.contains(document.activeElement) ? document.activeElement.getAttribute("href") : null;
      el.outerHTML = homeFriendsPanel(list, 0, live.list.all || list.length);
      const again = focused && $$("#h42-in .fr42 a").find(x => x.getAttribute("href") === focused);
      if (again) again.focus({ preventScroll: true });
    });
    $$("#h42-in .feed .grp").forEach(btn => {
      const toggle = e => { if (e.target.closest("a")) return; const open = !btn.classList.contains("open");
        btn.classList.toggle("open", open); btn.setAttribute("aria-expanded", open ? "true" : "false");
        const kids = document.getElementById(btn.getAttribute("aria-controls")); if (kids) kids.hidden = !open; };
      btn.addEventListener("click", toggle);
      btn.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggle(e); } });
    });
    const lb = $("#h42-in .lb42");
    if (lb) $$(".tabs a", lb).forEach(a => { const go = e => { e.preventDefault(); const t = a.dataset.t;
      $$(".tabs a", lb).forEach(x => { x.classList.toggle("on", x === a); x.setAttribute("aria-selected", x === a ? "true" : "false"); });
      $$("[data-p]", lb).forEach(x => x.classList.toggle("on", x.dataset.p === t)); fitAct42(); };
      a.addEventListener("click", go); a.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") go(e); }); });
  }
  // ---- trending, featured profile (signed out), news, poll + community
  const mp = h.most_played.slice(0, 4), m0 = (mp[0] && mp[0].minutes) || 1;
  const trend = mp.length ? panel("Trending games, past 7 days", `<div class="tr">${mp.map((g, i) => `<a class="tile2" href="${gameHref(g.game_id, g.name)}"><div class="art" style="height:132px">${gameArt(g.game_id, g.name)}<span class="rk">#${i + 1}</span><span class="nmx">${esc(g.name)}</span></div><div class="st"><b>${hrsShort(g.minutes)} h</b> past 7 days<span class="hb"><i style="width:${Math.max(2, Math.round(g.minutes / m0 * 100))}%"></i></span></div></a>`).join("")}</div>`, ` <a class="more" href="/games">All games »</a>`, "strip4") : "";
  const feat = (!u && h.featured && h.featured.handle) ? (() => {
    const f = h.featured, live = f.presence && f.presence.status !== "offline";
    const play = live && f.presence.game_name ? `<div class="fp-play">Playing ${esc(f.presence.game_name)}</div>` : "";
    const when = f.member_since ? `member since ${fullDate.format(new Date(f.member_since))}` : "";
    const loc = f.location || (f.country ? countryName(f.country) : "");
    const listen = live && !f.presence.game_name ? listenText(f.presence) : "";
    const statusHtml = listen
      ? listenChip(listen, "status listen")
      : `<span class="status"><span class="dot ${live ? esc(f.presence.status) : "offline"}"></span>${live ? "Online" : "Offline"}</span>`;
    const meta = [statusHtml, when, loc && esc(loc)].filter(Boolean).join(" · ");
    const bg = (f.top_games && f.top_games[0] && f.top_games[0].game_id) || "";
    const nick = f.display_name || f.handle;
    return panel("Featured profile", `<div class="featp"${bg ? ` style="background-image:url(${gartUrl(bg)})"` : ""}><div class="fp-l"><div class="fp-who">${avatar(f.avatar, 72)}<div>
      <h3><a href="/u/${encodeURIComponent(f.handle)}">${esc(nick)}</a> <small>@${esc(f.handle)}</small></h3>
      <div class="fp-st">${meta}</div>
      ${play}
      <div class="fp-go"><a class="btn" href="/u/${encodeURIComponent(f.handle)}">View ${esc(nick)}'s profile »</a></div>
    </div></div></div><div class="fp-r"><div class="fp-card"><div class="fp-kpis"><div><span>Total hours</span><b>${nf.format(Math.round((f.total_min || 0) / 60))}</b></div><div><span>Past 7 days</span><b>${f.tenths_7d != null ? (f.tenths_7d / 10).toFixed(1) : hrsShort(f.minutes_7d)}</b></div><div><span>Games</span><b>${nf.format(f.games || 0)}</b></div></div>
      ${(f.top_games || []).map(g => `<div class="fp-g">${icon(g.game_id, g.name)}<span>${esc(g.name)}</span><span class="n">${hrsShort(g.minutes)} h</span></div>`).join("")}</div>
      <div class="mut" style="margin-top:8px;font-size:11px">Profiles are public unless the player chooses otherwise.</div></div></div>`, ` <a class="more" href="/games">More profiles »</a>`);
  })() : "";
  const tops = (!u && h.top_players && h.top_players.length) ? panel("Top players, past 7 days",`<table class="topl2"><tbody>${h.top_players.slice(0, 8).map((r, i) => `<tr><td class="rk">${i + 1}</td><td class="who"><a href="/u/${encodeURIComponent(r.handle)}">${avatar(r.avatar, 22)}<span>${esc(r.display_name || r.handle)}</span></a></td><td class="gm">${r.top_game ? esc(r.top_game) : ""}</td><td class="n">${h1(r.tenths)}</td></tr>`).join("")}</tbody></table><div class="per" style="padding:6px 10px;font-size:11px;color:var(--dim)">Hours, past 7 days. Only players who opted in to Top players show up here. Sign up to join »</div>`, ` <a class="more" href="/games">Leaderboards »</a>`) : "";
  const how = "";
  const news = h.news.length ? panel(u ? "News" : "Latest news", h.news.slice(0, 3).map(n => `<div class="ni${n.image ? " has-img" : ""}">${n.image ? `<a class="nimg" href="${esc(n.url)}" tabindex="-1"><img ${newsSrc(n.image)} alt="" loading="lazy"></a>` : ""}<div><h4><a href="${esc(n.url)}">${esc(cleanNewsTitle(n.title))}</a></h4><div class="d">${fullDate.format(new Date(n.at))}</div>${n.summary ? `<p class="sum">${esc(cleanSummary(n.summary))}</p>` : ""}<a class="rm" href="${esc(n.url)}">Read more »</a></div></div>`).join(""), ` <a class="more" href="/news">More news »</a>`) : "";
  const pollP = panel("Quick poll", `<div class="poll2" id="poll42"><span class="dimt">Loading…</span></div>`);
  const commP = panel("Community", `<div class="comm2"><div class="discord-box"><div class="dl"><img src="/assets/discord-symbol-white.svg" alt=""></div><div><a href="${DISCORD}" rel="noopener">Fraglink on Discord</a><small>Chat, feedback and release news</small></div></div><div class="more-links"><a href="/news">» News</a><br><a href="/download">» Download the app</a></div></div>`);
  const two = `<div class="two" id="h42-two">${pollP}${commP}</div>`;
  let rest = u ? (news + two) : (feat + `<div class="land-two"><div>${trend}</div><div>${tops}</div></div>` + `<div class="land-two"><div>${news}</div><div>${pollP}</div></div>`);
  if (cs === "c2") {
    const weekH = Math.round((s.minutes_7d || 0) / 60);
    const hourLab = (s.minutes_7d || 0) >= 60 && weekH === 1 ? "Hour tracked, past 7 days" : "Hours tracked, past 7 days";
    const c2 = panel("Community stats", `<table class="t2"><tbody>
      <tr><td>${s.registered === 1 ? "Registered player" : "Registered players"}</td><td class="n">${nf.format(s.registered || 0)}</td></tr>
      <tr><td><span class="dot online"></span>Online now</td><td class="n">${nf.format(s.online || 0)}</td></tr>
      <tr><td>${s.in_game === 1 ? "Playing a game now" : "Playing games now"}</td><td class="n">${nf.format(s.in_game || 0)}</td></tr>
      <tr><td>${hourLab}</td><td class="n">${hrsShort(s.minutes_7d)}</td></tr>
    </tbody></table>`, "", "cst");
    rest = `<div class="c2-body"><div class="c2-main">${trend}${how}${news}</div><div class="c2-side">${c2}${pollP}${commP}</div></div>`;
  }
  $("#h42-rest").innerHTML = rest;
  if (!u) fillDownload();
  loadPoll42();
  // ---- bottom strip (Admin switch "Home page stats strip"): community total
  if (h.stats_strip !== false && (s.minutes_total || 0) >= 60) {
    $("#f2-strip").innerHTML = `<div class="fstat"><div class="wrap">Our members have tracked <b>${nf.format(Math.round(s.minutes_total / 60))}</b> hours</div></div>`;
  }
};
/* Every [data-game-count] keeps its HTML fallback unless a count arrives. */
function showGameCount(n) {
  if (n == null || n === "") return;
  $$("[data-game-count]").forEach(el => { el.textContent = nf.format(n); });
}
function fetchGameCount() {
  fetch(API + "/games/count").then(r => r.ok ? r.json() : null).then(d => { if (d) showGameCount(d.total); }).catch(() => {});
}

pages.download = () => {
  fillDownload();
  fetchGameCount();
};
pages.games = async () => {
  const root = document.querySelector(".games-page");
  if (!root) return;
  const upd = root.querySelector("[data-updates]");
  const box = root.querySelector(".g-search-box");
  const q = root.querySelector("#games-q");
  const hint = root.querySelector("[data-hint]");
  const tryRow = root.querySelector("[data-try]");
  const list = root.querySelector("[data-list]");
  const none = root.querySelector("[data-none]");
  const refine = root.querySelector("[data-refine]");
  const suggest = root.querySelector("#games-suggest");
  const form = root.querySelector("#games-req");
  const askOut = root.querySelector(".g-ask-out");
  const askLink = root.querySelector("[data-ask-in]");
  const updDate = shortMonthFmt({ day: "numeric", month: "short", year: "numeric" });
  try {
    const u = await api("/games/updates");
    const rows = u.updates || [];
    upd.innerHTML = rows.length
      ? `<ul class="g-upd">${rows.map(e => `<li><time>${updDate.format(new Date(e.at))}</time><span>${e.game_id ? gameLink(e.game_id, e.game_name || e.summary, null, esc(e.summary)) : esc(e.summary)}</span></li>`).join("")}</ul>`
      : `<p class="empty">No catalogue updates yet.</p>`;
  } catch (e) {
    upd.innerHTML = `<p class="empty">${esc(e.message || "Could not load updates.")}</p>`;
  }

  const LIMIT = 50;
  const SUGGEST = 8;
  const MIN = 2;
  const ALIASES = {
    cs2: "counter strike 2",
    gta: "grand theft auto",
    wow: "world of warcraft",
    pubg: "battlegrounds",
    cod: "call of duty",
    lol: "league of legends",
    ff: "final fantasy",
    r6: "rainbow six"
  };
  const TRIES = ["Call of Duty", "World of Warcraft", "Counter-Strike", "GTA", "Final Fantasy"];
  const fold = s => (s || "").normalize("NFKD").replace(/[\u0300-\u036f]/g, "").replace(/[™®©]/g, "").toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
  const nameNorm = s => fold(s);
  const romanVars = s => {
    const out = new Set([s]);
    [["iii", "3"], ["ii", "2"], ["iv", "4"]].forEach(([rom, num]) => {
      if (new RegExp(`\\b${rom}\\b`).test(s)) out.add(s.replace(new RegExp(`\\b${rom}\\b`, "g"), num));
      if (new RegExp(`\\b${num}\\b`).test(s)) out.add(s.replace(new RegExp(`\\b${num}\\b`, "g"), rom));
    });
    return [...out];
  };
  const expand = raw => {
    const f = fold(raw);
    const out = new Set(romanVars(f));
    if (ALIASES[f]) romanVars(ALIASES[f]).forEach(v => out.add(v));
    const swapped = f.split(" ").map(w => ALIASES[w] || w).join(" ");
    if (swapped !== f) romanVars(swapped).forEach(v => out.add(v));
    return [...out].filter(Boolean);
  };
  const dist = (a, b, max) => {
    if (a === b) return 0;
    if (Math.abs(a.length - b.length) > max) return max + 1;
    const prev = new Array(b.length + 1);
    for (let j = 0; j <= b.length; j++) prev[j] = j;
    for (let i = 1; i <= a.length; i++) {
      let last = prev[0], min = (prev[0] = i);
      for (let j = 1; j <= b.length; j++) {
        const cur = prev[j];
        prev[j] = a[i - 1] === b[j - 1] ? last : 1 + Math.min(last, prev[j], prev[j - 1]);
        last = cur;
        if (prev[j] < min) min = prev[j];
      }
      if (min > max) return max + 1;
    }
    return prev[b.length];
  };
  const fuzzy = (n, q) => {
    if (q.length < 3) return false;
    const max = q.length >= 6 ? 2 : 1;
    if (n.length >= q.length && dist(n.slice(0, q.length), q, max) <= max) return true;
    return n.split(" ").some(w => Math.abs(w.length - q.length) <= max && dist(w, q, max) <= max);
  };
  const startsWord = (n, q) => n.startsWith(q) && (n.length === q.length || n[q.length] === " ");
  const wordStart = (n, q) => {
    const qw = q.split(" ").filter(Boolean), nw = n.split(" ").filter(Boolean);
    if (!qw.length) return false;
    if (qw.length === 1) return nw.some(w => w.startsWith(qw[0]));
    for (let i = 0; i <= nw.length - qw.length; i++) {
      if (qw.every((w, k) => {
        const nwWord = nw[i + k];
        const last = k === qw.length - 1;
        return last ? nwWord.startsWith(w) : startsWord(nwWord, w);
      })) return true;
    }
    return false;
  };
  // 4 prefix, 3 word-start, 2 contains, 1 fuzzy, 0 none
  // g is a catalogue row: [id, name, appid, slug, genre, platforms, merged ids]
  const rankGame = (g, raw) => {
    const r = rank(g[1], raw);
    if (r >= 2) return r;
    const term = fold(raw);
    return (g[6] || []).some(a => fold(a).includes(term)) ? 2 : r;
  };
  const rank = (name, raw) => {
    let best = 0;
    const nVars = romanVars(fold(name));
    for (const qv of expand(raw)) {
      for (const n of nVars) {
        if (startsWord(n, qv)) return 4;
        if (wordStart(n, qv)) best = Math.max(best, 3);
        else if (n.includes(qv)) best = Math.max(best, 2);
        else if (fuzzy(n, qv)) best = Math.max(best, 1);
      }
    }
    return best;
  };
  const highlight = (name, raw) => {
    const qs = expand(raw).sort((a, b) => b.length - a.length);
    const lower = name.toLowerCase();
    for (const qv of qs) {
      const i = lower.indexOf(qv);
      if (i >= 0) return esc(name.slice(0, i)) + "<mark>" + esc(name.slice(i, i + qv.length)) + "</mark>" + esc(name.slice(i + qv.length));
    }
    // Folded match: walk the original and mark the span that folds to the first query variant.
    const target = qs[0];
    if (!target) return esc(name);
    let built = "", fi = 0, start = -1, end = -1, acc = "";
    for (let i = 0; i < name.length; i++) {
      const f = fold(name[i]);
      if (!f) continue;
      if (start < 0 && target[fi] && f === target[fi]) { start = i; fi++; acc = f; if (fi === target.length) { end = i + 1; break; } }
      else if (start >= 0) {
        if (target[fi] && (acc + f) === target.slice(0, fi + 1)) { fi++; acc += f; if (fi === target.length) { end = i + 1; break; } }
        else if (f === target[0]) { start = i; fi = 1; acc = f; }
        else { start = -1; fi = 0; acc = ""; }
      }
    }
    if (start >= 0 && end > start) return esc(name.slice(0, start)) + "<mark>" + esc(name.slice(start, end)) + "</mark>" + esc(name.slice(end));
    return esc(name);
  };
  const letterOf = name => {
    const ch = [...(name || "")].find(c => /\p{L}|\p{N}/u.test(c));
    return (ch || "?").toUpperCase();
  };
  const thumbHtml = g => {
    const app = g[2] ? ` data-appid="${esc(String(g[2]))}"` : "";
    return `<span class="g-thumb" aria-hidden="true"${app} style="background:${artGrad(g[1])}"><span class="g-letter">${esc(letterOf(g[1]))}</span></span>`;
  };
  const paintThumbs = scope => {
    requestAnimationFrame(() => {
      $$(".g-row[data-id]", scope).forEach(row => {
        const box = row.querySelector(".g-thumb");
        if (!box || box.querySelector("img")) return;
        const sources = [];
        // The slot is a 92x43 capsule, so a known Steam header fills it first.
        // The site's cached/curated icon is next; a 404 leaves the lettered tile.
        if (row.dataset.appid) sources.push("/api/v1/art/" + encodeURIComponent(row.dataset.appid) + ".jpg");
        sources.push("/icons/games/64/" + encodeURIComponent(row.dataset.id) + ".png");
        const img = document.createElement("img");
        img.width = 92; img.height = 43; img.alt = "";
        img.loading = box.closest("#games-suggest") ? "eager" : "lazy";
        img.decoding = "async";
        let i = 0;
        const next = () => {
          if (i >= sources.length) { img.remove(); return; }
          const u = sources[i++];
          img.classList.toggle("sq", u.includes("/icons/games/"));
          img.src = u;
        };
        img.addEventListener("error", next);
        img.addEventListener("load", () => img.classList.add("on"), { once: true });
        box.appendChild(img);
        next();
      });
    });
  };
  const rowHtml = (g, raw, extra) =>
    `<a class="g-row glink" href="${gameHref(g[0], g[1], g[3])}" title="${esc(g[1])}" data-id="${esc(g[0])}"${g[2] ? ` data-appid="${esc(String(g[2]))}"` : ""}>${thumbHtml(g)}<span class="g-name">${raw ? highlight(g[1], raw) : esc(g[1])}</span>${extra || ""}</a>`;

  const readQuery = () => (new URLSearchParams(location.search).get("q") || "");
  const setUrl = (term, push) => {
    const url = term.trim() ? "/games?q=" + encodeURIComponent(term.trim()) : "/games";
    history[push ? "pushState" : "replaceState"]({ q: term }, "", url);
    if (askLink) askLink.setAttribute("href", "/login?next=" + encodeURIComponent(term.trim() ? "/games?q=" + term.trim() : "/games"));
  };

  let all = [];
  let active = -1;
  let suggestions = [];
  let trendingIds = new Set();
  const trendTag = id => trendingIds.has(id) ? `<span class="trend-tag">Trending</span>` : "";

  const closeSuggest = () => {
    suggest.hidden = true; suggest.innerHTML = ""; active = -1; suggestions = [];
    q.setAttribute("aria-expanded", "false");
    q.removeAttribute("aria-activedescendant");
  };
  const moveActive = dir => {
    if (!suggestions.length) return;
    active = (active + dir + suggestions.length) % suggestions.length;
    $$("li", suggest).forEach((li, i) => li.setAttribute("aria-selected", i === active ? "true" : "false"));
    const on = suggest.children[active];
    if (on) { q.setAttribute("aria-activedescendant", on.id); on.scrollIntoView({ block: "nearest" }); }
  };
  const pickSuggestion = i => {
    const g = suggestions[i]; if (!g) return;
    const href = gameHref(g[0], g[1], g[3]);
    if (href) { location.href = href; return; }
    q.value = g[1];
    closeSuggest();
    setUrl(g[1], true);
    render();
  };
  const showSuggest = (term, hits) => {
    suggestions = hits.slice(0, SUGGEST);
    if (!suggestions.length || fold(term).length < MIN) { closeSuggest(); return; }
    suggest.innerHTML = suggestions.map((g, i) =>
      `<li id="gsug-${i}" role="option" aria-selected="${i === 0 ? "true" : "false"}">${rowHtml(g, term, trendTag(g[0]))}</li>`
    ).join("");
    suggest.hidden = false;
    active = 0;
    q.setAttribute("aria-expanded", "true");
    q.setAttribute("aria-activedescendant", "gsug-0");
    paintThumbs(suggest);
  };

  const offerRequest = term => {
    none.hidden = false;
    none.innerHTML = `No games match “${esc(term)}”. You can request it below.`;
    if (form) {
      form.name.value = term.slice(0, 80);
      form.name.dispatchEvent(new Event("input"));
    }
    root.querySelector(".g-ask")?.scrollIntoView({ block: "nearest" });
  };

  function render() {
    const term = (q.value || "").trim();
    const f = fold(term);
    closeSuggest();
    refine.hidden = true;
    if (f.length < MIN) {
      list.hidden = true; list.innerHTML = "";
      none.hidden = true; none.textContent = "";
      if (tryRow) tryRow.hidden = false;
      setUrl("", false);
      return;
    }
    if (tryRow) tryRow.hidden = true;
    const scored = [];
    for (const g of all) {
      const r = rankGame(g, term);
      if (r) scored.push([r, g]);
    }
    scored.sort((a, b) => b[0] - a[0] || a[1][1].localeCompare(b[1][1]));
    const strong = scored.filter(x => x[0] >= 2);
    const used = strong.length ? strong : scored;
    const total = used.length;
    if (!total) {
      list.hidden = true; list.innerHTML = "";
      offerRequest(term);
      return;
    }
    none.hidden = true; none.textContent = "";
    const shown = used.slice(0, LIMIT).map(x => x[1]);
    list.hidden = false;
    list.innerHTML = shown.map(g => rowHtml(g, term, trendTag(g[0]))).join("");
    paintThumbs(list);
    refine.hidden = total <= LIMIT;
    if (total > LIMIT) refine.textContent = `Showing ${LIMIT} of ${total.toLocaleString("en")} matches. Refine your search to see more.`;
  }

  try {
    const r = await fetch(API + "/games/catalogue", { headers: { Accept: "application/json" } });
    if (!r.ok) throw new Error("Could not load the games list.");
    const d = await r.json();
    all = (d.games || []).map(g => Array.isArray(g) ? g : [g.id, g.name, g.steam_appid, g.slug]);
    const n = d.total || all.length;
    if (hint) hint.textContent = "Search " + n.toLocaleString("en") + " supported games";
    if (tryRow) {
      tryRow.hidden = false;
      tryRow.innerHTML = "Try: " + TRIES.map(s => `<button type="button" data-try-q="${esc(s)}">${esc(s)}</button>`).join("");
    }
    const initial = readQuery();
    if (initial) { q.value = initial; render(); }
    else q.focus();
    loadTabExtras();
  } catch (e) {
    if (hint) hint.textContent = e.message || "Could not load the games list.";
  }

  let timer;
  const onType = () => {
    const term = q.value;
    setUrl(term, false);
    const f = fold(term);
    if (f.length < MIN) { render(); return; }
    render();
    // Re-open suggestions after render() closes them, from the same ranking.
    const scored = [];
    for (const g of all) {
      const r = rankGame(g, term);
      if (r) scored.push([r, g]);
    }
    scored.sort((a, b) => b[0] - a[0] || a[1][1].localeCompare(b[1][1]));
    const strong = scored.filter(x => x[0] >= 2);
    showSuggest(term, (strong.length ? strong : scored).map(x => x[1]));
  };
  q.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(onType, 60); });
  q.addEventListener("keydown", e => {
    if (e.key === "ArrowDown") { e.preventDefault(); if (suggest.hidden) onType(); else moveActive(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); moveActive(-1); }
    else if (e.key === "Enter") {
      if (!suggest.hidden && active >= 0) { e.preventDefault(); pickSuggestion(active); }
    } else if (e.key === "Escape") { if (!suggest.hidden) { e.preventDefault(); closeSuggest(); } }
  });
  suggest.addEventListener("mousedown", e => {
    const li = e.target.closest("li"); if (!li) return;
    e.preventDefault();
    pickSuggestion([...suggest.children].indexOf(li));
  });
  document.addEventListener("click", e => { if (box && !box.contains(e.target)) closeSuggest(); });
  tryRow.addEventListener("click", e => {
    const b = e.target.closest("[data-try-q]"); if (!b) return;
    q.value = b.dataset.tryQ;
    setUrl(q.value, true);
    render();
    q.focus();
  });
  window.addEventListener("popstate", () => {
    const term = readQuery();
    if (q.value !== term) q.value = term;
    render();
  });


  const artThumb = (id, name, appid) => {
    const srcs = [];
    if (appid) srcs.push("/api/v1/art/" + appid + ".jpg");
    if (id) srcs.push("/api/v1/game-art/" + encodeURIComponent(id) + ".jpg");
    const letter = `<span class="g-letter">${initial(name)}</span>`;
    return `<div class="art">${srcs.length ? `<img src="${esc(srcs[0])}" alt="" loading="lazy" data-broken-remove>` : letter}`;
  };
  const tile = (g, i, hours, tag, ranked) => {
    const href = gameHref(g.game_id, g.name, g.slug);
    const img = artThumb(g.game_id, g.name, g.steam_appid);
    const rk = ranked === false ? "" : `<span class="rk">#${i + 1}</span>`;
    return `<a class="tile2" href="${href}">${img}${rk}${tag ? `<span class="trend-tag">Trending</span>` : ""}<span class="nmx">${esc(g.name)}</span></div>${hours != null ? `<div class="st"><b>${hrsShort(g.minutes)} h</b> past 7 days</div>` : `<div class="st">New on the list</div>`}</a>`;
  };
  async function loadTabExtras() {
    const mostEl = root.querySelector("[data-most-played]");
    const newEl = root.querySelector("[data-new-list]");
    let tab = null;
    try { tab = await api("/games/tab"); } catch (e) { return; }
    trendingIds = new Set(tab.trending || []);
    const most = tab.most_played || [];
    if (mostEl) {
      if (!most.length) mostEl.hidden = true;
      else {
        mostEl.hidden = false;
        root.querySelector("[data-most-body]").innerHTML = `<div class="tr">${most.map((g, i) => tile(g, i, g.minutes, trendingIds.has(g.game_id))).join("")}</div>`;
      }
    }
    const fresh = tab.new_to_list || [];
    if (newEl) {
      if (!fresh.length) newEl.hidden = true;
      else {
        newEl.hidden = false;
        root.querySelector("[data-new-body]").innerHTML = `<div class="tr">${fresh.map((g, i) => tile(g, i, null, trendingIds.has(g.game_id), false)).join("")}</div>`;
      }
    }
  }

  const signedIn = !!(token() && me());
  if (form) form.hidden = !signedIn;
  if (askOut) askOut.hidden = signedIn;
  if (signedIn && form) {
    loadTurnstile();
    const listed = form.querySelector("[data-listed]");
    const msg = form.querySelector("[data-ask-msg]");
    const nameIn = form.name;
    const already = () => {
      const n = nameNorm(nameIn.value);
      const hit = n && all.find(([, name]) => nameNorm(name) === n);
      if (hit) { listed.hidden = false; listed.innerHTML = "Already listed: " + gameLink(hit[0], hit[1], hit[3]); form.querySelector("[type=submit]").disabled = true; }
      else { listed.hidden = true; listed.textContent = ""; form.querySelector("[type=submit]").disabled = false; }
    };
    nameIn.addEventListener("input", already);
    form.addEventListener("submit", async e => {
      e.preventDefault();
      already();
      if (form.querySelector("[type=submit]").disabled) return;
      const btn = form.querySelector("[type=submit]");
      btn.disabled = true; msg.hidden = true;
      try {
        const r = await api("/games/requests", { method: "POST", body: {
          name: form.name.value.trim(),
          exe_or_link: form.exe_or_link.value.trim(),
          note: form.note.value.trim(),
          turnstile: turnstileToken(form)
        }});
        if (r.already_listed) { listed.hidden = false; listed.textContent = "Already listed: " + r.game.name; showOk(msg, "That game is already on the list."); }
        else if (r.already_requested) showOk(msg, "That's already on the request list. We've noted another report.");
        else { showOk(msg, "Thanks — we've got your request."); form.exe_or_link.value = ""; form.note.value = ""; }
      } catch (x) { showErr(msg, x); }
      finally { btn.disabled = false; turnstileReset(); already(); }
    });
  }
};


/* ---------- players: find a player, and the past-7-days board ---------- */
pages.players = async () => {
  const form = $("#players-find");
  if (form) form.addEventListener("submit", e => {
    e.preventDefault();
    const q = (form.q.value || "").trim().replace(/^@/, "");
    if (q) location.href = "/u/" + encodeURIComponent(q);
  });
  const box = $("[data-players-list]");
  try {
    const h = await api("/home?tz=" + encodeURIComponent(TZ));
    const rows = h.top_players || [];
    const board = box.closest("section");
    if (rows.length < 5) { if (board) board.hidden = true; return; }
    if (board) board.hidden = false;
    box.innerHTML = `<table class="topl2"><tbody>${rows.map((r, i) => `<tr><td class="rk">${i + 1}</td><td class="who"><a href="/u/${encodeURIComponent(r.handle)}">${avatar(r.avatar, 22)}<span>${esc(r.display_name || r.handle)}</span></a></td><td class="gm">${r.top_game ? esc(r.top_game) : ""}</td><td class="n">${h1(r.tenths)}</td></tr>`).join("")}</tbody></table>`;
  } catch (e) { box.innerHTML = `<p class="alert err" style="margin:18px">${esc(e.message)}</p>`; }
};

/* ---------- game page: "Your activity" (signed in only) ---------- */
/* The description is cut to a few lines; "Show more" is rechecked as the window changes. */
let gpResize = null;
const clock = iso => new Intl.DateTimeFormat("en-AU", { hour: "numeric", minute: "2-digit", hour12: true, timeZone: ZONE }).format(new Date(iso));
/* "21 Dec", with the year once it is not this one. */
const actDate = iso => (dayKey(iso).slice(0, 4) === dayKey(Date.now()).slice(0, 4) ? dateFmt : fullDate).format(new Date(iso));
const durShort = sec => {
  sec = Math.max(0, Math.round(sec || 0));
  const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60);
  return h >= 1 ? h + " h" + (m > 0 ? " " + m + " min" : "") : Math.max(1, m) + " min";
};
function yourActivityHtml(name, a) {
  if (!a.played) {
    return `<section class="panel ya" aria-label="Your activity"><h2><span class="tab">Your activity</span></h2><div class="body"><p><b>You haven't tracked ${esc(name)} yet.</b> Launch the game with the Fraglink desktop app running to record your sessions here.</p>${a.app_linked ? "" : `<p><a class="btn dl" href="/download">Download Fraglink</a></p>`}</div></section>`;
  }
  const wow = a.game_id === "wow" || a.game_id === "wow_forever";
  const week = a.tenths_7d ? h1(a.tenths_7d) : a.minutes_7d ? (a.minutes_7d / 60).toFixed(1) + " h" : "0 h";
  const stat = (v, l) => `<div><b>${v}</b><span>${l}</span></div>`;
  const sessions = (a.recent || []).length ? `<div><div class="ya-h">Recent sessions</div><ul class="ya-sess">${a.recent.map(r => `<li><span class="d">${actDate(r.started_at)} · ${clock(r.started_at)}</span><span class="h">${durShort(r.duration_s)}</span></li>`).join("")}</ul></div>` : "";
  const friends = (a.friends || []).length ? `<div class="ya-fr"><div class="ya-h" title="Only friends whose game history is visible to you are shown.">Friends who play</div>${a.friends.map(f => {
    const nm = f.display_name || f.handle, href = "/u/" + encodeURIComponent(f.handle);
    return `<div class="fr"><a href="${href}" tabindex="-1" aria-hidden="true">${friendListAvatar(f.avatar, 28, f.handle, nm)}</a><a href="${href}">${esc(nm)}</a><span class="hrs">${totalLabel(f.total_min)}</span></div>`;
  }).join("")}</div>` : "";
  return `<section class="panel ya" aria-label="Your activity">
    <h2><span class="tab">Your activity</span><a class="more" href="/u/${encodeURIComponent(a.handle)}/activity">View my activity »</a></h2>
    <div class="body">
      <div class="stats">
        ${stat(totalLabel(a.total_min), wow ? "Your playtime (incl. /played)" : "Your playtime")}
        ${stat(week, "Past 7 days")}
        ${stat(a.last_played_at ? actDate(a.last_played_at) : "–", "Last played")}
        ${stat(a.last_session_s ? durShort(a.last_session_s) : "–", "Last session")}
      </div>
      ${sessions || friends ? `<div class="ya-cols">${sessions}${friends}</div>` : ""}
      ${wow ? `<div class="ya-foot"><a href="/connect/wow${a.game_id === "wow_forever" ? "?version=forever" : ""}">Import WoW /played »</a><a href="/connect/battlenet">Linked characters »</a></div>` : ""}
    </div>
  </section>`;
}
function hideYourActivity() {
  $$("[data-ya]").forEach(box => { box.hidden = true; box.innerHTML = ""; });
}
// Signed out or switched account in another tab, or back to a page kept from before that.
let yaShownFor = null;
addEventListener("storage", e => { if ((e.key === TK || e.key === null) && token() !== yaShownFor) hideYourActivity(); });
addEventListener("pageshow", e => { if (e.persisted && token() !== yaShownFor) hideYourActivity(); });
let yaAsked = null; // one request per page view, shared by the page's own redraws
async function showYourActivity(root, slug, d) {
  const t = token();
  if (!t || !me()) return;
  let asked = yaAsked, a;
  try {
    if (!asked || asked.key !== t + slug) asked = yaAsked = { key: t + slug, answer: api("/games/page/" + encodeURIComponent(slug) + "/me?tz=" + encodeURIComponent(TZ)) };
    a = await asked.answer;
  } catch (e) { if (yaAsked === asked) yaAsked = null; return; }
  const box = $("[data-ya]", root);
  // signed out (or another account) while we waited, or the page was redrawn
  if (!box || token() !== t || a.game_id !== d.game_id) return;
  box.innerHTML = yourActivityHtml(d.name, a);
  box.hidden = false;
  yaShownFor = t;
}

pages.game = async () => {
  const root = document.querySelector("[data-game-root]");
  if (!root) return;
  const slug = decodeURIComponent((location.pathname.split("/").filter(Boolean)[1] || "").trim());
  if (!slug) {
    root.innerHTML = `<p class="empty">That game is not on the list. <a href="/games">Back to Games</a>.</p>`;
    return;
  }
  let d;
  try { d = await api("/games/page/" + encodeURIComponent(slug)); }
  catch (e) {
    document.title = "Game not found · Fraglink";
    root.innerHTML = `<section class="head"><div><h1>Game not found</h1><div class="sub">${esc(e.message || "That game is not on the list.")}</div></div></section><p><a href="/games">Back to Games</a></p>`;
    return;
  }
  document.title = d.name + " · Fraglink";
  window.flCrumb([[d.name]]);
  const srcs = [];
  if (d.game_id) srcs.push("/api/v1/game-art/" + encodeURIComponent(d.game_id) + ".jpg");
  if (d.steam_appid) srcs.push("/api/v1/art/" + d.steam_appid + ".jpg");
  const letter = `<span class="g-letter">${initial(d.name)}</span>`;
  const art = srcs.length
    ? `<img src="${esc(srcs[0])}" alt="${esc(d.name)}" width="230" height="107" data-art-fallbacks="${esc(srcs.slice(1).join(" "))}">`
    : letter;
  const about = d.description
    ? `<p class="gp-about">${esc(d.description)}${d.description_source === "Wikipedia" && d.description_url ? ` <a class="gp-src" href="${esc(d.description_url)}" rel="noopener">From Wikipedia</a>` : ""}</p><button type="button" class="btn sm" data-gp-more hidden>Show more</button>`
    : "";
  const store = (d.store && d.store.url)
    ? `<p class="gp-store"><a class="btn" href="${esc(d.store.url)}" rel="noopener nofollow" target="_blank">${esc(d.store.label || "Official site")}</a></p>`
    : "";
  const gpTime = min => (min || 0) < 60 ? `${nf.format(Math.round(min || 0))} min` : `${hrsShort(min)} h`;
  const gs = d.stats;
  const imported = gs && (gs.has_imported || gs.total_minutes > gs.tracked_minutes);
  const impNote = imported ? `Includes imported${gs.tracked_minutes > 0 ? ` · ${gpTime(gs.tracked_minutes)} tracked on Fraglink` : ""}` : "";
  const stats = d.stats_visible && gs
    ? `<div class="stats gp-stats" aria-label="Game stats">
        <div><b>${gpTime(gs.total_minutes)}</b><span>Community total</span>${impNote ? `<small class="gp-sup">${impNote}</small>` : ""}</div>
        <div><b>${nf.format(gs.players_this_week || 0)}</b><span>Players, past 7 days</span></div>
        <div><b>${nf.format(gs.sessions || 0)}</b><span>${gs.sessions === 1 ? "Tracked session" : "Tracked sessions"}</span></div>
      </div>`
    : `<div class="gp-stats gp-stats-empty" aria-label="Game stats">
        <p class="gp-note">${(d.min_players || 1) <= 1 ? "Hours and player counts show up once someone plays this with Fraglink." : `Hours and player counts show up once ${nf.format(d.min_players)} people have played this with Fraglink.`}</p>
        ${token() && me() ? "" : `<a class="btn sm" href="/download">Get Fraglink</a>`}
      </div>`;
  const top = (d.top_players_visible && d.top_players && d.top_players.length)
    ? `<section class="panel">
        <h2><span class="tab">Top players</span><span class="more">Past 7 days</span></h2>
        <div class="body">
          <table class="t2"><tbody>${d.top_players.map(p => {
            const name = esc(p.display_name || p.handle);
            return `<tr><td class="rk">${p.rank}</td><td><a href="/u/${encodeURIComponent(p.handle)}">${name}</a><span class="hndl">@${esc(p.handle)}</span></td><td class="n">${gpTime(p.minutes)}</td></tr>`;
          }).join("")}</tbody></table>
        </div>
      </section>`
    : "";
  const newsItems = (d.news || []).map(n => {
    const when = n.at ? `<time>${fullDate.format(new Date(n.at))}</time>` : `<time></time>`;
    const title = n.url
      ? `<a href="${esc(n.url)}" rel="noopener">${esc(n.title)}</a>`
      : `<span>${esc(n.title)}</span>`;
    return `<li>${when}${title}</li>`;
  }).join("");
  const news = newsItems
    ? `<section class="panel">
        <h2><span class="tab">News</span>${d.news_source && d.news_source.trim().toLowerCase() !== "news" ? `<span class="more">${esc(d.news_source)}</span>` : ""}<a class="more" href="/news">All news »</a></h2>
        <div class="body"><ul class="g-upd">${newsItems}</ul></div>
      </section>`
    : `<section class="panel">
        <h2><span class="tab">News</span></h2>
        <div class="body"><p class="empty">No news for this game yet.</p></div>
      </section>`;
  const info = d.info || {};
  const rows = [["Developer", info.developer], ["Publisher", info.publisher], ["Released", info.release_date], ["Genres", info.genres], ["Platforms", info.platforms]]
    .filter(([, v]) => v)
    .map(([lab, v]) => `<dt>${esc(lab)}</dt><dd>${esc(v)}</dd>`)
    .join("");
  const infoPanel = `<section class="panel gp-info">
      <h2><span class="tab">Game info</span>${d.info_source ? `<span class="more">${esc(d.info_source)}</span>` : ""}</h2>
      <div class="body">${rows ? `<dl class="kv">${rows}</dl>` : `<p class="empty">We don't have store or catalogue info for this game yet. If you can fill it in, <a href="/contact">tell us</a>.</p>`}</div>
    </section>`;
  root.innerHTML = `
  <section class="head">
    <div class="gp-art">${art}</div>
    <div>
      <h1>${esc(d.name)}${d.verified ? VTICK : ""}</h1>
      <div class="sub">Hours on Fraglink, who's playing, info and news.</div>
      ${about}
      ${store}
    </div>
  </section>
  <div data-ya hidden></div>
  ${stats}
  <div class="g2v">
    <div class="col stack">${top}${news}</div>
    <aside class="col stack">${infoPanel}</aside>
  </div>
  <section class="panel g-ask">
    <h2><span class="tab">Missing info?</span></h2>
    <div class="body"><p>If something on this page is wrong or missing, <a href="/contact">tell us</a>.</p></div>
  </section>`;
  const more = root.querySelector("[data-gp-more]");
  if (gpResize) { removeEventListener("resize", gpResize); gpResize = null; }
  if (more) {
    const p = root.querySelector(".gp-about");
    // Offered only while the clamp is actually cutting text off.
    const fit = () => { if (more.isConnected && !p.classList.contains("open")) more.hidden = !(p.scrollHeight > p.clientHeight + 2); };
    more.addEventListener("click", () => { p.classList.add("open"); more.remove(); });
    fit();
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(fit);
    gpResize = fit;
    addEventListener("resize", gpResize);
  }
  const img = root.querySelector("[data-art-fallbacks]");
  if (img) {
    const rest = (img.getAttribute("data-art-fallbacks") || "").split(/\s+/).filter(Boolean);
    img.addEventListener("error", () => {
      if (rest.length) { img.src = rest.shift(); return; }
      img.replaceWith(Object.assign(document.createElement("span"), { className: "g-letter", textContent: (d.name || "?").trim().charAt(0).toUpperCase() || "?" }));
    });
  }
  showYourActivity(root, slug, d);
  const thin = !d.description && !(info.developer || info.publisher || info.release_date || info.genres || info.platforms) && !(d.news || []).length;
  const tries = Number(root.getAttribute("data-gp-tries") || "0");
  if (thin && tries < 2) {
    root.setAttribute("data-gp-tries", String(tries + 1));
    setTimeout(() => { if (location.pathname.indexOf("/games/") === 0) pages.game(); }, tries ? 5000 : 2000);
  }
};

pages.login = () => {
  if (token() && me()) { location.replace(safeNext(qs("next")) || "/"); return; }
  loadTurnstile();
  const f = $("#login"), err = $("#err"), mf = $("#mfa");
  if (qs("signedout")) showOk(err, "You're signed out.");
  let ticket = null;
  const done = r => { setSession(r.token, r.user); location.href = safeNext(qs("next")) || "/"; };
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true; const b = $("button", f); b.disabled = true;
    try {
      const r = await api("/auth/login", { method: "POST", body: { email: f.login.value.trim(), password: f.password.value, turnstile: turnstileToken(f) } });
      if (r.mfa_required) { ticket = r.mfa_token; f.hidden = true; mf.hidden = false; mf.code.focus(); return; }
      done(r);
    } catch (x) { showErr(err, x); b.disabled = false; turnstileReset(); }
  });
  mf.addEventListener("submit", async e => {
    e.preventDefault(); const me2 = $("#mfa-err"); me2.hidden = true; const b = $("button", mf); b.disabled = true;
    try { done(await api("/auth/mfa", { method: "POST", body: { mfa_token: ticket, code: mf.code.value.trim() } })); }
    catch (x) { showErr(me2, x); b.disabled = false; if (x.code === "mfa_expired") setTimeout(() => location.reload(), 2500); }
  });
};

pages.signup = () => {
  if (token() && me()) { location.replace("/"); return; }
  const blockUntil = Number(localStorage.getItem("fl_dob_block_until") || 0);
  if (blockUntil > Date.now()) {
    const f = $("#signup"), err = $("#err");
    if (f) f.hidden = true;
    showErr(err, new Error("Sorry, you aren't eligible to create a Fraglink account right now."));
    return;
  }
  loadTurnstile();
  const f = $("#signup"), err = $("#err");
  const ysel = f.dob_year, dsel = f.dob_day;
  const yNow = new Date().getFullYear();
  for (let y = yNow; y >= 1900; y--) ysel.insertAdjacentHTML("beforeend", `<option value="${y}">${y}</option>`);
  for (let d = 1; d <= 31; d++) dsel.insertAdjacentHTML("beforeend", `<option value="${String(d).padStart(2, "0")}">${d}</option>`);
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true;
    if (f.password.value !== f.password2.value) { showErr(err, new Error("The passwords don't match.")); return; }
    if (!f.dob_year.value || !f.dob_month.value || !f.dob_day.value) {
      showErr(err, new Error("Please enter your date of birth.")); return;
    }
    const birth_date = `${f.dob_year.value}-${f.dob_month.value}-${f.dob_day.value}`;
    const b = $("button", f); b.disabled = true;
    try {
      const r = await api("/auth/signup", { method: "POST", body: { email: f.email.value.trim(), handle: f.handle.value.trim(), password: f.password.value, birth_date, turnstile: turnstileToken(f) } });
      setSession(r.token, r.user);
      location.href = "/u/" + encodeURIComponent(r.user.handle) + "?welcome=1" + (r.user.email ? "&sent=1" : "");
    } catch (x) {
      if (x.code === "too_young") {
        localStorage.setItem("fl_dob_block_until", String(Date.now() + 24 * 3600 * 1000));
        f.hidden = true;
      }
      showErr(err, x); b.disabled = false; turnstileReset();
    }
  });
};


pages.forgot = () => {
  loadTurnstile();
  const f = $("#forgot"), err = $("#err");
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true; const b = $("button", f); b.disabled = true;
    try {
      const r = await api("/auth/forgot", { method: "POST", body: { email: f.email.value.trim(), turnstile: turnstileToken(f) } });
      showOk(err, r.mail_live ? "If that email is on a Fraglink account, a reset link is on its way. It works for 1 hour. Can't find it? Check your junk or spam folder." : "Reset emails aren't working yet, sorry. Contact support (below) and we'll get you back in.");
    } catch (x) { showErr(err, x); turnstileReset(); }
    b.disabled = false;
  });
};

pages.contact = () => {
  loadTurnstile();
  const f = $("#contact"), err = $("#err");
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true; const b = $("button", f); b.disabled = true;
    try {
      await api("/contact", { method: "POST", body: { name: f.name.value.trim(), email: f.email.value.trim(), topic: f.topic.value, message: f.message.value.trim(), turnstile: turnstileToken(f) } });
      f.reset(); showOk(err, "Sent! We'll get back to you by email.");
    } catch (x) { showErr(err, x); }
    turnstileReset(); b.disabled = false;
  });
};

pages.status = () => {
  const set = (k, ok, text) => { const li = $(`#st-list [data-k="${k}"]`); li.className = ok ? "up" : "down"; $(".st-v", li).textContent = text; };
  const SEV = { minor: "Minor", major: "Major", maintenance: "Maintenance" };
  const when = t => sepMonth(new Date(t).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short", timeZone: ZONE }));
  const run = async () => {
    let site = false, api_ = false, live = false;
    try { const r = await fetch("/", { cache: "no-store", method: "HEAD" }); site = r.ok; } catch (e) { /* down */ }
    set("site", site, site ? "Up" : "Down");
    const t0 = performance.now();
    try {
      const r = await fetch("/api/v1/status", { cache: "no-store" });
      if (!r.ok) throw new Error(String(r.status));
      const d = await r.json(), ms = Math.round(performance.now() - t0);
      api_ = d.api && d.database && d.database.ok; live = d.live && d.live.ok;
      set("api", api_, api_ ? `Up · ${ms} ms` : "Down");
      set("live", live, d.maintenance ? "Maintenance" : live ? "Up" : "Down");
      const inc = d.incidents || [];
      $("#st-inc").innerHTML = inc.length ? inc.map(i => `<article class="inc ${esc(i.severity)}"><h3>${esc(i.title)} <span class="tag">${SEV[i.severity] || ""}</span>${i.resolved_at ? ` <span class="tag ok">Resolved</span>` : ` <span class="tag bad">Ongoing</span>`}</h3><div class="hint">${when(i.started_at)}${i.resolved_at ? ` – ${when(i.resolved_at)}` : ""}</div>${i.body ? `<p>${esc(i.body)}</p>` : ""}</article>`).join("") : `<div class="empty">No incidents reported.</div>`;
    } catch (e) { set("api", false, "Down"); set("live", false, "Unknown"); $("#st-inc").innerHTML = `<div class="empty">Couldn't load incidents.</div>`; }
    const all = site && api_ && live;
    $("#st-summary").className = "st-sum " + (all ? "up" : "down");
    $("#st-summary").textContent = all ? "All systems working" : "Some things aren't working right now";
    $("#st-when").textContent = `Checked ${new Date().toLocaleTimeString()} from your browser. Rechecks every 60 seconds.`;
  };
  run(); setInterval(run, 60000);
};

pages.reset = () => {
  const f = $("#reset"), err = $("#err"), t = qs("token");
  const done = $("#reset-done"), msg = $("#done-msg"), note = $("#done-note"), links = $("#done-links");
  // The form goes away for good (success or a dead link) and the panel says what happened.
  const finish = (ok, text, hint, html) => {
    f.hidden = true; done.hidden = false;
    if (ok) showOk(msg, text); else showErr(msg, new Error(text));
    note.textContent = hint || ""; note.hidden = !hint;
    links.innerHTML = html;
  };
  const deadLink = text => finish(false, text, "Reset links work once, for 1 hour. You can ask for a new one.",
    `<a class="btn dl" href="/forgot">Get a new reset link</a><a href="/login" style="margin-left:auto">Back to sign in</a>`);
  if (!t) { deadLink("This page needs the link from your reset email."); return; }
  const b = $("button", f);
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true;
    if (f.password.value !== f.password2.value) return showErr(err, new Error("The passwords don't match."));
    b.disabled = true;
    try {
      await api("/auth/reset", { method: "POST", body: { token: t, password: f.password.value } });
      clearSession(); f.reset();
      finish(true, "Your password has been changed.", "You've been signed out everywhere else, including the app. Sign in with your new password.",
        `<a class="btn dl" href="/login">Sign in</a>`);
    } catch (x) {
      if (x.code === "bad_token") deadLink("That reset link has expired or was already used.");
      else { showErr(err, x.status >= 500 ? new Error("Something went wrong on our side and your password wasn't changed. Please try again in a minute.") : x); b.disabled = false; }
    }
  });
};

pages.verify = async () => {
  const m = $("#msg"), t = qs("token");
  if (!t) { showErr(m, new Error("This page needs the link from your email.")); return; }
  try {
    const r = await api("/auth/verify", { method: "POST", body: { token: t } });
    if (r.verified) {
      showOk(m, "Thanks, your email is confirmed.");
      const u = me(); if (u) setSession(token(), Object.assign(u, { email_verified: true }));
      $$(".verify-bar:not(.delete-bar)").forEach(el => el.remove());
      sessionStorage.removeItem("fl_vb_closed");
    }
    else showErr(m, new Error("This link was for an email address that's no longer on the account."));
  } catch (x) { showErr(m, x); }
};

/* ----- profile ----- */
const GPAGE = 15;
function crestSvg(kind, emblem, i) {
  const id = "cg" + i;
  const pal = { gold: ["#f6d98a", "#c9962f", "#7a5410"], silver: ["#eef2f6", "#9aa7b5", "#4d5866"], platinum: ["#eef2f6", "#9aa7b5", "#4d5866"], bronze: ["#e0b07a", "#b87333", "#6a3e14"], orange: ["#f7c27a", "#d9822b", "#7a4310"], ruby: ["#f0a0a8", "#b4233a", "#5c101c"], cobalt: ["#9ec4f0", "#3d6ea8", "#1a3358"] };
  const [a, b, c] = pal[kind] || pal.gold;
  const marks = {
    B: `<text x="24" y="33" text-anchor="middle" font-size="16" font-weight="800" fill="#2a1a06" font-family="Georgia,serif">B</text>`,
    clock: `<circle cx="24" cy="28" r="8" fill="none" stroke="#2a1a06" stroke-width="1.8"/><path d="M24 23.5v5l3.2 2" fill="none" stroke="#2a1a06" stroke-width="1.8" stroke-linecap="round"/>`,
    grid: `<rect x="17" y="21" width="6" height="6" rx="1" fill="#2a1a06"/><rect x="25" y="21" width="6" height="6" rx="1" fill="#2a1a06"/><rect x="17" y="29" width="6" height="6" rx="1" fill="#2a1a06"/><rect x="25" y="29" width="6" height="6" rx="1" fill="#2a1a06"/>`,
    cal: `<rect x="16.5" y="20" width="15" height="14" rx="1.5" fill="none" stroke="#2a1a06" stroke-width="1.6"/><path d="M16.5 24.5h15M20 18.5v3.5M28 18.5v3.5" stroke="#2a1a06" stroke-width="1.6" stroke-linecap="round"/><path d="M20.2 29.2l2.2 2.2 5-5" fill="none" stroke="#2a1a06" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>`,
    game: `<rect x="16" y="23" width="16" height="10" rx="3" fill="none" stroke="#2a1a06" stroke-width="1.6"/><path d="M20 28h4M22 26v4" stroke="#2a1a06" stroke-width="1.5" stroke-linecap="round"/><circle cx="28.5" cy="27" r="1" fill="#2a1a06"/><circle cx="30.5" cy="29.2" r="1" fill="#2a1a06"/>`,
  };
  return `<svg class="crest" viewBox="0 0 48 56" width="48" height="56" aria-hidden="true"><defs><linearGradient id="${id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${a}"/><stop offset=".55" stop-color="${b}"/><stop offset="1" stop-color="${c}"/></linearGradient></defs><path d="M4 3h40v28c0 11-9 19-20 23C13 50 4 42 4 31z" fill="#05080c"/><path d="M6 5h36v26c0 10-8 17.5-18 21C14 48.5 6 41 6 31z" fill="url(#${id})"/><path d="M9 8h30v22c0 8.5-6.5 15-15 18.5C15.5 45 9 38.5 9 30z" fill="none" stroke="#ffffff70" stroke-width="1.2"/>${marks[emblem] || ""}</svg>`;
}
function msCrest(it, i) {
  const tier = it.tier || "gold";
  const emblem = it.category === "hours" ? "clock" : it.category === "library" ? "grid" : it.category === "streaks" ? "cal" : it.category === "depth" || it.category === "pace" ? "game" : "B";
  if (it.key === "joined") return crestSvg("gold", "B", i);
  if (it.key === "hours") return crestSvg("silver", "clock", i);
  if (it.key === "library") return crestSvg("orange", "grid", i);
  if (it.key === "streak") return crestSvg("gold", "cal", i);
  if (it.key === "top_game" || it.game_id) {
    const ic = it.game_id && iconCache[it.game_id];
    return `<span class="tic wow">${crestSvg("bronze", ic ? "" : "game", i)}${ic ? icon(it.game_id, it.game_name || "") : ""}</span>`;
  }
  return crestSvg(tier, emblem, i);
}
const WOWLINK = {
  path: (handle, c) => `/u/${encodeURIComponent(handle)}/wow/${c.game_id === "wow_forever" ? "forever" : "retail"}/${encodeURIComponent(c.id)}`,
  parse: path => { const m = /^\/u\/([^/]+)\/wow\/(retail|forever)\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/?$/i.exec(path);
    if (!m) return null; try { return { handle: decodeURIComponent(m[1]), game_id: m[2] === "forever" ? "wow_forever" : "wow", id: m[3] }; } catch (_) { return null; } }
};
/* Pager: "‹ Prev  11–20 of 248  Next ›" (buttons carry data-off). */
function pagerHtml(off, lim, total, term) {
  if (!total) return "";
  const from = off + 1, to = Math.min(off + lim, total), nf_ = n => n.toLocaleString("en");
  return `<div class="pager"><button type="button" class="btn sm" data-off="${Math.max(0, off - lim)}" ${off ? "" : "disabled"}>‹ Prev</button>
    <span>${nf_(from)}–${nf_(to)} of ${nf_(total)}${term ? ` matching “${esc(term)}”` : ""}</span>
    <button type="button" class="btn sm" data-off="${off + lim}" ${to < total ? "" : "disabled"}>Next ›</button></div>`;
}
/* Search box with clear (x): filters as you type. */
function searchBox(ph, id) { return `<span class="sbox"><input class="t" type="search" id="${id}" placeholder="${esc(ph)}" autocomplete="off" spellcheck="false"><button type="button" class="sx-clear" aria-label="Clear search" hidden>&times;</button></span>`; }
function wireSearch(input, onChange) {
  const x = input.parentNode.querySelector(".sx-clear");
  const run = () => { if (x) x.hidden = !input.value; onChange(input.value.trim().toLowerCase()); };
  input.addEventListener("input", run);
  input.addEventListener("keydown", e => { if (e.key === "Escape" && input.value) { e.preventDefault(); input.value = ""; run(); } });
  if (x) x.addEventListener("click", () => { input.value = ""; run(); input.focus(); });
}
function COUNTRIES() {
  if (COUNTRIES.c) return COUNTRIES.c;
  const dn = new Intl.DisplayNames(["en"], { type: "region" }), out = [];
  for (let a = 65; a <= 90; a++) for (let b = 65; b <= 90; b++) { const c = String.fromCharCode(a, b); try { const n = dn.of(c); if (n && n !== c && !/Unknown/.test(n)) out.push([c, n]); } catch (e) { } }
  return (COUNTRIES.c = out.filter(([c]) => !["AA", "QM", "QN", "QO", "QP", "QQ", "QR", "QS", "QT", "QU", "QV", "QW", "QX", "QY", "QZ", "XA", "XB", "XK", "ZZ", "EU", "EZ", "UN"].includes(c) || c === "XK").sort((x, y) => x[1].localeCompare(y[1])));
}
function countryName(c) { try { return new Intl.DisplayNames(["en"], { type: "region" }).of(c); } catch (e) { return c; } }
// Flags are served from our own site (flag-icons, MIT; see /flags/LICENSE.txt). Codes we have an image for:
const FLAGS = new Set("AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CP CR CU CV CW CX CY CZ DE DG DJ DK DM DO DZ EC EE EG EH ER ES ET EU FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU IC ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PC PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM UN US UY UZ VA VC VE VG VI VN VU WF WS XK YE YT ZA ZM ZW".split(" "));
function flag(c) { return c && FLAGS.has(c) ? `<img class="flag" src="/flags/${c.toLowerCase()}.png" width="20" height="15" alt="" loading="lazy">` : ""; }
pages.profile = async () => {
  const root = $("#profile");
  const bits = location.pathname.replace(/^\/u\/?/, "").replace(/\/$/, "").split("/").filter(Boolean);
  const handle = decodeURIComponent(bits[0] || "");
  const wowAll = bits.length === 2 && bits[1] === "wow";
  const wowDeep = bits.length === 4 && bits[1] === "wow" && ["retail", "forever"].includes(bits[2]);
  const msPage = bits.length === 2 && bits[1] === "milestones";
  // Sections with their own address: the old layout is one long page, so these scroll to them.
  const subPage = bits.length === 2 && ["games", "activity", "friends", "media"].includes(bits[1]) ? bits[1] : "";
  if (!handle) { location.replace(me() ? "/u/" + encodeURIComponent(me().handle) : "/login"); return; }
  if (bits.length > 1 && !wowAll && !wowDeep && !msPage && !subPage) { root.innerHTML = `<div class="narrow panel"><h2>${htab("Not found")}</h2><div class="body"><p>That page isn't on Fraglink.</p></div></div>`; return; }
  document.title = handle + " · Fraglink";
  let p;
  try { p = await api(profilePath(handle), { keepSession: true }); }
  catch (e) {
    if (e.status === 401) {
      root.innerHTML = `<div class="narrow panel"><h2>${htab(esc(handle))}</h2><div class="body"><p>This profile is only visible to signed-in Fraglink players.</p><p><a class="btn" href="/login?next=${encodeURIComponent(location.pathname)}">Sign in</a> <a class="btn dl" href="/signup">Create an account</a></p></div></div>`;
      return;
    }
    root.innerHTML = e.status === 404
      ? `<div class="narrow panel"><h2>${htab("Not found")}</h2><div class="body"><p>There's no Fraglink player called <b>${esc(handle)}</b>.</p></div></div>`
      : `<div class="narrow alert err">${esc(e.message)}</div>`;
    return;
  }
  // old username (renamed by staff): show the new address
  if (p.handle && p.handle.toLowerCase() !== String(handle).toLowerCase()) history.replaceState(null, "", "/u/" + encodeURIComponent(p.handle) + (wowDeep ? "/wow/" + bits[2] + "/" + encodeURIComponent(bits[3]) : wowAll ? "/wow" : msPage ? "/milestones" : subPage ? "/" + subPage : "") + location.search + location.hash);
  if (p.private) {
    const nm = esc(p.display_name || p.handle), next = encodeURIComponent(location.pathname + location.search);
    // Friend actions: hidden for yourself, friends and test accounts (server says can_add).
    let act = "";
    if (p.relation === "outgoing") act = `<span class="muted" style="margin-right:8px">Request sent</span><button class="btn sm" type="button" data-cancel-req>Cancel</button>`;
    else if (p.relation === "incoming") act = `<button class="btn dl" type="button" data-accept>Accept friend request</button>`;
    else if (p.can_add) act = !token() ? `<a class="btn blue" href="/login?next=${next}">Sign in to add ${nm}</a>` : `<button class="btn blue" type="button" data-add>+ Add friend</button>`;
    else if (!token()) act = `<a class="btn" href="/login?next=${next}">Sign in</a>`;
    root.innerHTML = `<div class="narrow panel"><h2>${htab(nm)}</h2><div class="body" style="display:flex;gap:16px;align-items:center">${avatar(p.avatar, 64)}<div><p>This profile is private. Only ${nm}'s friends can see it.</p>
      <div class="pact">${act}</div><div class="alert err" data-perr hidden style="margin-top:8px"></div></div></div></div>`;
    const box = $(".pact", root), perr = $("[data-perr]", root);
    const run = async (b, fn, done) => { b.disabled = true; perr.hidden = true; try { await fn(); box.innerHTML = done; wire(); } catch (x) { b.disabled = false; showErr(perr, x); } };
    const wire = () => {
      const add = $("[data-add]", box), can = $("[data-cancel-req]", box), acc = $("[data-accept]", box);
      if (add) add.addEventListener("click", () => run(add, () => api("/friends/request", { method: "POST", body: { handle: p.handle } }),
        `<span class="muted" style="margin-right:8px">Request sent</span><button class="btn sm" type="button" data-cancel-req>Cancel</button>`));
      if (can) can.addEventListener("click", () => run(can, () => api("/friends/" + encodeURIComponent(p.handle), { method: "DELETE" }),
        `<button class="btn blue" type="button" data-add>+ Add friend</button>`));
      if (acc) acc.addEventListener("click", () => run(acc, async () => { await api("/friends/respond", { method: "POST", body: { handle: p.handle, accept: true } }); location.reload(); }, `<span class="muted">✓ Friends</span>`));
    };
    wire();
    return;
  }
  // The server gates Forever public lookups separately from ownership verification.
  const poppable = c => FEATURES.wow_characters && !c.hidden && (c.details_enabled === true || c.game_id === "wow" && c.verified);
  const wowCard = (c, showRealm = true) => {
    const col = WOW.color(c.class), cls = WOW.cls(c.class);
    const tick = c.verified ? `<span class="wc-tick" title="On the linked Battle.net account" aria-label="Verified on the linked Battle.net account">✓</span>` : "";
    const guild = c.show_guild && c.guild ? `<div class="wc-g">${wowGuildText(c.guild, wowGuildArmory(c))}</div>` : "";
    const faction = String(c.faction || "").toUpperCase(), facName = faction === "HORDE" ? "Horde" : faction === "ALLIANCE" ? "Alliance" : "";
    const fac = facName ? `<span class="wc-fac wc-fac-${facName.toLowerCase()}">${factionCrest(c.faction)}${facName}</span>` : "";
    const realm = showRealm && wowRealm(c) ? `<span class="wc-realm" title="${esc(wowRealm(c))}">${esc(wowRealm(c))}</span>` : "";
    const foot = fac || realm ? `<div class="wc-foot">${fac}${realm}</div>` : "";
    const ini = esc(String(c.name || "?").slice(0, 2));
    const lvl = Number(c.level) > 0 ? `Level ${c.level}` : "";
    const line = [lvl && `<span class="wc-lv">${esc(lvl)}</span>`, cls && `<span class="wc-cl">${esc(cls)}</span>`].filter(Boolean).join(" ");
    const open = poppable(c);
    return `<div class="wc${open ? " wc-click" : ""}" style="--cls:${col}"${open ? ` data-wcid="${esc(c.id)}" tabindex="0" role="button" aria-label="Open ${esc(c.name)} character details"` : ""}><div class="wc-p"><span class="wc-ini">${ini}</span>${WOWAV.image(c, 'class="r" loading="lazy"')}${tick}</div><div class="wc-t"><div class="wc-n">${esc(c.name)}</div>${line ? `<div class="wc-meta">${line}</div>` : ""}${guild}${foot}</div></div>`;
  };
  const wireWowPop = () => {
    if (root._wowpop) return;
    root._wowpop = true;
    const resolve = async () => {
      const link = WOWLINK.parse(location.pathname), normal = "/u/" + encodeURIComponent(p.handle);
      if (!link || link.handle.toLowerCase() !== p.handle.toLowerCase()) {
        if (wowDeep && !link) history.replaceState(null, "", normal); return;
      }
      const requested = location.pathname;
      try {
        const c = await api(`/users/${encodeURIComponent(p.handle)}/wow/${encodeURIComponent(link.id)}/share`);
        if (location.pathname !== requested) return;
        if (c.game_id !== link.game_id) throw 0;
        await WOWPOP.open(p.handle, c, { deep: true, returnUrl: history.state && history.state.wowReturn || normal });
      } catch (_) { if (location.pathname === requested) history.replaceState(null, "", normal); }
    };
    WOWPOP.setResolver(resolve); queueMicrotask(resolve);
    const go = n => {
      const c = (p.wow_characters || []).find(x => String(x.id) === n.dataset.wcid);
      if (c && poppable(c)) WOWPOP.open(p.handle, c);
    };
    root.addEventListener("click", e => {
      if (e.target.closest("a, button")) return;
      const n = e.target.closest("[data-wcid]");
      if (n && root.contains(n)) go(n);
    });
    root.addEventListener("keydown", e => {
      if (e.key !== "Enter" && e.key !== " ") return;
      const n = e.target.closest("[data-wcid]");
      if (!n || e.target !== n) return;
      e.preventDefault();
      go(n);
    });
  };
  const wowShow = p.wow_show === "wow" || p.wow_show === "wow_forever" || p.wow_show === "none" ? p.wow_show : "both";
  const wowRows = flav => (p.wow_characters || []).filter(c => !c.hidden && (c.game_id === "wow_forever" ? "wow_forever" : "wow") === flav);
  const currentWowFlav = () => {
    const b = $("[data-wflav][aria-pressed='true'], [data-flav][aria-pressed='true']", root);
    return (b && (b.dataset.wflav || b.dataset.flav)) || wowOpen || "wow";
  };
  const refreshVisibleWow = () => {
    const flav = currentWowFlav();
    const gal = $("[data-wowgal]", root);
    if (gal) {
      gal.innerHTML = groupWowRealms(wowRows(flav)).map(g => `<section class="wow-realm"><h2>${esc(g.realm)}${g.showRegion ? ` <span class="sub">${esc(g.region)}</span>` : ""}<span class="wow-realm-count" aria-label="${g.rows.length} characters">${g.rows.length}</span></h2><div class="wow-gal">${g.rows.map(c => wowCard(c, false)).join("")}</div></section>`).join("") || `<p class="empty">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`;
      WOWAV.fill(root, p.handle);
      return;
    }
    const box = $("[data-wowcards]", root);
    if (!box) return;
    const rows = wowRows(flav).slice().sort((a, b) => (a.featured || 9) - (b.featured || 9));
    box.innerHTML = rows.slice(0, 6).map(c => wowCard(c)).join("") || `<p class="empty" style="padding:8px 0">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`;
    WOWAV.fill(box, p.handle);
  };
  // The server refreshes stale cards in the background; keep pulling while it
  // says it is still going (wow_refreshing), so the last cards get their level too.
  const pullFreshWowCards = (tries = 0) => {
    if (!p.wow_refreshing && tries > 0) return;
    setTimeout(async () => {
      try {
        const fresh = await api("/users/" + encodeURIComponent(p.handle) + "/profile?limit=" + GPAGE + "&tz=" + encodeURIComponent(TZ), { keepSession: true });
        if (!fresh || !Array.isArray(fresh.wow_characters)) return;
        p.wow_characters = fresh.wow_characters;
        p.wow_refreshing = fresh.wow_refreshing === true;
        refreshVisibleWow();
        if (p.wow_refreshing && tries < 8) pullFreshWowCards(tries + 1);
      } catch (e) {}
    }, 2500);
  };
  const bothSides = wowRows("wow").length > 0 && wowRows("wow_forever").length > 0;
  const wowToggle = typeof p.wow_toggle === "boolean" ? p.wow_toggle : wowShow === "both" && bothSides;
  const wowOpen = p.wow_open === "wow" || p.wow_open === "wow_forever" || p.wow_open === "none" ? p.wow_open
    : wowShow === "none" ? "none"
    : wowShow === "wow" || wowShow === "wow_forever" ? wowShow
    : bothSides ? (p.wow_default === "wow_forever" ? "wow_forever" : "wow")
    : wowRows("wow_forever").length && !wowRows("wow").length ? "wow_forever" : "wow";
  const manage = p.relation === "self" ? `<a href="/settings#wow">Manage</a>` : "";
  if (msPage) {
    document.title = "Milestones · " + (p.display_name || p.handle);
    window.flCrumb([[p.display_name || p.handle, "/u/" + encodeURIComponent(p.handle)], ["Milestones"]]);
    if (!p.milestones) {
      root.innerHTML = `<div class="narrow"><p>This player isn't sharing milestones.</p><p><a href="/u/${encodeURIComponent(p.handle)}">« Back to profile</a></p></div>`;
      return;
    }
    const M = p.milestones;
    const catalog = Array.isArray(M.catalog) ? M.catalog : [];
    const earned = M.earned || 0, total = M.total || 46;
    const pct = total ? Math.round(earned * 100 / total) : 0;
    const closest = catalog.find(x => x.closest);
    const listed = (p.games || []).filter(g => g.listed !== false)[0];
    const bg = listed && !isUnlisted(listed.game_id) ? gartUrl(listed.game_id) : "";
    const cats = [["all", "All", total], ["hours", "Hours", 11], ["depth", "Game depth", 9], ["library", "Library", 7], ["streaks", "Streaks", 6], ["pace", "Sessions & pace", 7], ["community", "Community", 6]];
    const earnedLine = it => {
      const d = String(it.detail || "").trim();
      if (!d || d === "Earned") return "✓ EARNED";
      if (d.startsWith("Earned ")) return `✓ EARNED · ${esc(d.slice(7))}`;
      return `✓ EARNED · ${esc(d)}`;
    };
    const card = (it, i) => `<article class="ms-card ${it.earned ? "earned" : "locked"}${it.closest ? " closest" : ""}">${it.closest ? `<span class="tag">CLOSEST</span>` : ""}<div class="msi">${msCrest(it, i)}</div><div><span class="ms-tier">${esc(it.tier || "")}</span><b>${esc(it.title)}</b><small>${esc(it.line || "")}</small><em>${it.earned ? earnedLine(it) : `Locked · ${esc(it.detail || "")}`}</em>${it.earned ? "" : `<div class="pbar"><i style="width:${it.progress || 0}%"></i></div>`}</div></article>`;
    const paint = () => {
      const cat = root.dataset.cat || "all", st = root.dataset.st || "all";
      const rows = catalog.filter(it => (cat === "all" || it.category === cat) && (st === "all" || (st === "earned" ? it.earned : !it.earned)));
      const box = $("[data-mscat]", root);
      if (box) {
        if (!rows.length) box.innerHTML = `<p class="empty">No milestones match this filter.</p>`;
        else if (st === "all") {
          const earnedRows = rows.filter(it => it.earned);
          const lockedRows = rows.filter(it => !it.earned).sort((a, b) => (b.closest ? 1 : 0) - (a.closest ? 1 : 0));
          box.innerHTML = `${earnedRows.length ? `<h2 class="ms-sec">EARNED</h2><div class="ms-cat">${earnedRows.map(card).join("")}</div>` : ""}${lockedRows.length ? `<h2 class="ms-sec">LOCKED · NEXT UP</h2><div class="ms-cat">${lockedRows.map(card).join("")}</div>` : ""}`;
        } else box.innerHTML = `<div class="ms-cat">${rows.map(card).join("")}</div>`;
      }
      $$("[data-cat]", root).forEach(b => b.classList.toggle("on", b.dataset.cat === cat));
      $$("[data-st]", root).forEach(b => b.classList.toggle("on", b.dataset.st === st));
    };
    root.innerHTML = `<div class="ms-page"><a class="ms-back" href="/u/${encodeURIComponent(p.handle)}">« Back to profile</a>
      <section class="ms-hero"${bg ? ` style="background-image:url(${bg})"` : ""}><div class="in"><h1>${esc(p.display_name || p.handle)} · Milestones</h1>
      <div>${earned} / ${total} milestones earned (${pct}%)</div><div class="bar"><i style="width:${pct}%"></i></div>
      <div class="ms-stats"><div><b>${earned}</b><span>EARNED</span></div><div><b>${total - earned}</b><span>LOCKED</span></div><div><b>${closest ? closest.progress : 0}%</b><span>CLOSEST %</span></div></div></div></section>
      <div class="ms-filters"><div class="tabs">${cats.map(([id, label, n]) => `<button type="button" data-cat="${id}">${label} ${n}</button>`).join("")}</div>
      <div class="tabs"><button type="button" data-st="all">All</button><button type="button" data-st="earned">Earned</button><button type="button" data-st="locked">Locked</button></div></div>
      <div data-mscat></div></div>`;
    root.dataset.cat = "all"; root.dataset.st = "all";
    paint();
    root.addEventListener("click", e => {
      const c = e.target.closest("[data-cat]"), s = e.target.closest("[data-st]");
      if (c) { root.dataset.cat = c.dataset.cat; paint(); }
      if (s) { root.dataset.st = s.dataset.st; paint(); }
    });
    return;
  }
  if (wowAll) {
    document.title = "WoW characters · " + (p.display_name || p.handle);
    window.flCrumb([[p.display_name || p.handle, "/u/" + encodeURIComponent(p.handle)], ["WoW characters"]]);
    if (wowShow === "none" || wowOpen === "none") {
      root.innerHTML = `<div class="wow-page"><a href="/u/${encodeURIComponent(p.handle)}">← ${esc(p.display_name || p.handle)}</a><h1>WoW characters</h1><p class="empty">No WoW characters on this profile.</p>${manage ? `<p class="wow-foot">${manage}</p>` : ""}</div>`;
      return;
    }
    const paint = flav => { const box = $("[data-wowgal]", root); if (box) box.innerHTML = groupWowRealms(wowRows(flav)).map(g => `<section class="wow-realm"><h2>${esc(g.realm)}${g.showRegion ? ` <span class="sub">${esc(g.region)}</span>` : ""}<span class="wow-realm-count" aria-label="${g.rows.length} characters">${g.rows.length}</span></h2><div class="wow-gal">${g.rows.map(c => wowCard(c, false)).join("")}</div></section>`).join("") || `<p class="empty">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`; $$("[data-flav]", root).forEach(b => b.setAttribute("aria-pressed", b.dataset.flav === flav ? "true" : "false")); WOWAV.fill(root, p.handle); };
    const tog = wowToggle ? `<div class="seg" role="tablist" aria-label="Which roster to show"><button type="button" data-flav="wow" aria-pressed="${wowOpen === "wow"}">Retail</button><button type="button" data-flav="wow_forever" aria-pressed="${wowOpen === "wow_forever"}">Forever</button></div>` : "";
    root.innerHTML = `<div class="wow-page"><a class="wow-back" href="/u/${encodeURIComponent(p.handle)}">← ${esc(p.display_name || p.handle)}</a><div class="bar"><h1>WoW characters</h1>${tog}</div><div class="wow-realms" data-wowgal></div>${manage ? `<p class="wow-foot">${manage}</p>` : ""}</div>`;
    paint(wowOpen);
    wireWowPop();
    if (wowToggle) root.addEventListener("click", e => { const b = e.target.closest("[data-flav]"); if (!b) return; paint(b.dataset.flav); });
    pullFreshWowCards();
    return;
  }
  const pres = p.presence;
  const ids = [].concat((p.games || []).map(g => g.game_id), (p.recent || []).map(r => r.game_id), pres && pres.game_id ? [pres.game_id] : [], (p.friends || []).map(f => f.game_id), ((p.milestones && p.milestones.items) || []).map(m => m.game_id));
  await loadIcons(ids);
  document.title = (p.display_name || p.handle) + " · Fraglink";
  window.flCrumb([[p.display_name || p.handle]]);
  const self = p.relation === "self";
  const live = pres && pres.status !== "offline" && pres.game_name;
  const listedGames = (p.games || []).filter(g => g.listed !== false);
  const main = listedGames[0];
  const bannerG = live && !isUnlisted(pres.game_id) ? { game_id: pres.game_id, name: pres.game_name } : main;
  const total = p.overall ? p.overall.total_min : 0;

  let actions = "";
  if (p.relation === "none") actions = `<button class="btn blue" data-add>+ Add friend</button>`;
  else if (p.relation === "outgoing") actions = `<span class="btn" aria-disabled="true">Friend request sent</span>`;
  else if (p.relation === "incoming") actions = `<button class="btn dl" data-accept>Accept friend request</button>`;
  else if (self) actions = `<a class="btn" href="/settings">Edit profile</a> <button class="btn" type="button" data-share>Share profile</button>`;
  else if (p.relation === "friend") actions = `<span class="btn" aria-disabled="true">✓ Friends</span>`;
  else if (p.relation === "public" && !token()) actions = `<a class="btn blue" href="/signup">Join Fraglink to add ${esc(p.handle)}</a>`;

  const st = pres ? pres.status : null;
  const line = presenceLine(pres, true);
  let sub = pres ? `<span class="status hero-status" title="${esc(line.title)}">${presenceMark(line, pres)}${line.html}</span>` : "";
  if (p.friend_count != null) sub += (sub ? " · " : "") + `${p.friend_count} friend${p.friend_count === 1 ? "" : "s"}`;
  const badges = connIconsHtml(p.linked);
  const np = "";
  const sec = (title, body, right, cls, id) => `<section class="panel sx${cls ? " " + cls : ""}"${id ? ` id="${id}"` : ""}><h2>${htab(title, right ? `<span class="more">${right}</span>` : "")}</h2>${body}</section>`;
  const report = !self && token() ? `<div class="avlinks">${p.avatar && p.avatar.kind === "upload" ? `<a href="#" class="report" data-report>Report picture</a>` : ""}<a href="#" class="report flagit" data-report-profile>&#9873; Report this profile</a></div>` : "";
  const kpi = `<div class="kpi">${p.history_visible ? `<div><b>${total > 0 && total < 60 ? "&lt;1" : nf.format(Math.round(total / 60))}</b><span>Total hours</span></div><div${p.overall.week_label ? ` title="Tracked hours, ${esc(p.overall.week_label)}"` : ""}><b>${p.overall.tenths_7d != null ? (p.overall.tenths_7d / 10).toFixed(1) : hrsShort(p.overall.minutes_7d)}</b><span>Past 7 days</span></div>` : ""}${self || Array.isArray(p.friends) ? `<a href="${self ? "/friends" : "#friends"}" class="kf"><b>${p.friend_count}</b><span>Friends</span></a>` : `<div><b>${p.friend_count}</b><span>Friends</span></div>`}</div>`;
  const nick = p.display_name || p.handle, prevs = (p.previous_names || []).filter(n => n.toLowerCase() !== nick.toLowerCase() && n.toLowerCase() !== p.handle.toLowerCase());
  const head = `<section class="ph${bannerG ? "" : " noart"}"${bannerG ? ` style="background:${artBg(bannerG.game_id, bannerG.name)}"` : ""}><div class="inr">
      <div>${avatar(p.avatar, 184)}${report}</div>
      <div class="who"><h1><span class="pname"${prevs.length ? ` tabindex="0" data-tip="${esc("Previously known as: " + prevs.join(", "))}"` : ""}>${esc(p.display_name || p.handle)}</span> <small>@${esc(p.handle)}</small></h1>
      <div class="sub hero-status">${sub}</div>${badges}<div class="acts">${actions}</div></div>${kpi}</div></section>`;

  const welcome = qs("welcome") && self ? `<div class="alert ok" style="margin-bottom:12px">Welcome to Fraglink. <a href="/download">Download the app</a> and sign in with the same account to start tracking. You can pick a picture in <a href="/settings">Settings</a>.${qs("sent") ? " We sent a link to confirm your email. Can't find it? Check your junk or spam folder." : ""}</div>` : "";
  const pendingDelete = self && p.delete_after ? `<div class="alert err" style="margin-bottom:12px">This account will be deleted on ${fullDate.format(new Date(p.delete_after))}. Sign in again to keep it.</div>` : "";

  // Miniprofile (public profiles only): the owner gets the embed text and copy rows; everyone
  // else (signed out or another user) just sees the live image, linking to the profile.
  const shareUrl = siteBase() + "/u/" + encodeURIComponent(p.handle), sig = sigUrl(p.handle);
  const codes = [["Link", shareUrl], ["BBCode", `[url=${shareUrl}][img]${sig}[/img][/url]`], ["HTML", `<a href="${shareUrl}"><img src="${sig}" alt="${esc(p.display_name || p.handle)} on Fraglink" width="460" height="100"></a>`]];
  const miniprofile = !p.public_profile
    ? (self ? sec("Miniprofile", `<div class="body empty">Your profile is private (friends only), so there's no public link or signature image. <a href="/settings#privacy">Privacy settings</a></div>`) : "")
    : self ? sec("Miniprofile", `<div class="body mp">${sigPreview(p.handle)}
        <div class="mpt">Embed this anywhere (forums, blogs, Discord). It updates live.</div>
        <div class="mpcodes">${codes.map(([l, v]) => `<div class="code"><b>${l}</b><input class="t" readonly value="${esc(v)}"><button class="btn sm" type="button" data-copy="${esc(v)}">Copy</button></div>`).join("")}</div>
        <div class="mpt"><a href="/media">Media &amp; signatures »</a></div></div>`, `<a href="/media">Media &amp; signatures »</a>`, "", "media")
    : sec("Miniprofile", `<div class="body mp mpv"><a href="/u/${encodeURIComponent(p.handle)}" title="${esc(p.display_name || p.handle)} on Fraglink">${sigPreview(p.handle)}</a><div class="mpt"><a href="/media">Media &amp; signatures »</a></div></div>`, `<a href="/media">Media &amp; signatures »</a>`, "", "media");

  // Details: two-column grid. Status and friend count already live in the banner.
  const kv = (k, v) => v ? `<dt>${k}</dt><dd>${v}</dd>` : "";
  const loc = [p.location ? esc(p.location) : (p.country ? esc(countryName(p.country)) : ""), flag(p.country)].filter(Boolean).join(" ");
  const regionVal = p.gaming_region ? esc(p.gaming_region) : (p.country ? `${esc(countryName(p.country))} ${flag(p.country)}` : "");
  const gpItems = [["Genres", p.favorite_genres ? esc(p.favorite_genres) : ""], ["Usually on", p.usually_on ? esc(p.usually_on) : ""], ["Voice chat", p.voice_chat ? esc(p.voice_chat) : ""], ["Region", regionVal]].filter(([, v]) => v);
  const gpref = gpItems.length
    ? `<div class="gpref"><h3>Gaming preferences</h3><div class="gpref-grid">${gpItems.map(([k, v]) => `<dl class="kv"><dt>${k}</dt><dd>${v}</dd></dl>`).join("")}</div></div>`
    : self ? `<div class="gpref"><h3>Gaming preferences</h3><p class="gpref-empty">Add your gaming preferences in Settings</p></div>` : "";
  const details = sec("Details", `<div class="body"><div class="details-grid">
      <dl class="kv">${kv("Name", `${esc(nick)}${nick !== p.handle ? ` <span class="mut">(${esc(p.handle)})</span>` : ""}`)}${kv("Location", loc)}${kv("Age", p.age != null ? String(p.age) : "")}${kv("Gender", p.gender ? esc(p.gender) : "")}${kv("Real name", p.real_name ? esc(p.real_name) : "")}</dl>
      <dl class="kv">${kv("Style", p.gaming_style ? esc(p.gaming_style) : "")}${main ? kv("Main game", gameLink(main.game_id, main.name)) : ""}${kv("Member since", p.member_since ? fullDate.format(new Date(p.member_since)) : "")}</dl>
    </div></div>${p.about ? `<div class="about"><h3>About me</h3><p>${esc(p.about)}</p></div>` : ""}${gpref}`);
  let games, gamesRow;
  if (!p.history_visible && !p.games_visible) {
    const why = p.relation === "friend" || p.relation === "public" ? `${esc(p.handle)} keeps their play history private.` : `Add ${esc(p.handle)} as a friend to see their games and hours.`;
    games = sec("Games", `<div class="body empty">${why}</div>`);
  } else if (!p.games || !p.games.length) {
    games = sec("Games", `<div class="body empty">No hours recorded yet.${self ? ` <a href="/download">Get the app</a> and play something.` : ""}</div>`, "", "", "games");
  } else {
    const w7 = x => x.tenths_7d != null ? (x.tenths_7d > 0 ? h1(x.tenths_7d) : "-") : hours(x.minutes_7d);
    const row = g => `<tr><td><span class="gico">${g.listed === false && !self ? icon("manual:unlisted", g.name) : iconLink(g.game_id, g.name)}</span>${g.listed === false && !self ? `<span class="empty">${esc(g.name)}</span>` : gameLink(g.game_id, g.name)}${g.tier && g.tier !== "tracked" && g.tier !== "imported" ? ` <span class="tier">${esc(g.tier)}</span>` : ""}</td>
      <td class="n">${w7(g)}</td><td class="n">${hours(g.total_min)}</td><td class="n hide-sm">${live && pres.game_id === g.game_id ? `<span style="color:var(--online)">Now</span>` : lastPlayed(g.last_played_at)}</td></tr>`;
    const many = (p.games_total || p.games.length) > GPAGE;
    games = sec("Games", `
      <div class="gtb">${searchBox("Search games", "gq")}<span class="seg" role="tablist" aria-label="Which games to show"><button type="button" class="btn sm on" data-gf="all">All games</button><button type="button" class="btn sm" data-gf="week">Past 7 days</button></span><span class="mut" data-gcount>${p.games_total} game${p.games_total === 1 ? "" : "s"} shown</span></div>
      <table class="gt" style="width:100%;border-collapse:collapse"><thead><tr>${[["name", "Game", ""], ["week", "Past 7 days", "n"], ["total", "Total", "n"], ["recent", "Last played", "n hide-sm"]].map(([k, l, c]) => `<th class="${c} srt${k === "total" ? " on" : ""}" data-gs="${k}" tabindex="0" role="button" aria-sort="${k === "total" ? "descending" : "none"}" title="Sort by ${l.toLowerCase()}">${l}<i>${k === "total" ? " ▾" : ""}</i></th>`).join("")}</tr></thead>
      <tbody data-gbody>${p.games.map(row).join("")}</tbody>
      <tfoot><tr class="tot"><td>Overall hours</td><td class="n">${w7(p.overall)}</td><td class="n">${hours(p.overall.total_min)}</td><td class="hide-sm"></td></tr></tfoot></table>
      <div data-gpager>${many ? pagerHtml(0, GPAGE, p.games_total) : ""}</div>`, "", "", "games");
    gamesRow = row;
  }

  // Public cards: name, guild, class, avatar, verified tick. No hours and no past names.
  let wowc = "";
  const WC = (p.wow_characters || []).filter(c => !c.hidden);
  if (wowShow !== "none" && WC.length) {
    const ordered = flav => wowRows(flav).slice().sort((a, b) => (a.featured || 9) - (b.featured || 9));
    const grid = flav => { const rows = ordered(flav); return `<div class="wcs" data-wowcards>${rows.slice(0, 6).map(c => wowCard(c)).join("") || `<p class="empty" style="padding:8px 0">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`}</div><p class="wow-foot">${self ? `<a href="/settings#wow">Manage</a><span>·</span>` : ""}<a href="/u/${encodeURIComponent(p.handle)}/wow">View all</a></p>`; };
    const tog = wowToggle ? `<div class="seg" role="tablist" aria-label="Which roster to show"><button type="button" data-wflav="wow" aria-pressed="${wowOpen === "wow"}">Retail</button><button type="button" data-wflav="wow_forever" aria-pressed="${wowOpen === "wow_forever"}">Forever</button></div>` : "";
    wowc = sec("WoW characters", grid(wowOpen), tog);
  }

  // Milestones: real join date, hours, library and streaks from the server.
  let ach = "";
  const M = p.milestones;
  if (M && Array.isArray(M.items) && M.items.length) {
    const total = M.total || 46, earned = M.earned || M.items.length, pct = total ? Math.round(earned * 100 / total) : 0;
    const href = `/u/${encodeURIComponent(p.handle)}/milestones`;
    ach = sec("Milestones", `<div class="ms-grid">${M.items.slice(0, 6).map((it, i) => `<div class="ms-tile"><div class="msi">${msCrest(it, i)}</div><div><b>${esc(it.title)}</b><small>${esc(it.line || "")}</small><em>${esc(it.detail || "")}</em></div></div>`).join("")}</div><div class="ms-sum"><div class="ms-sum-l">${earned} of ${total} milestones earned<div class="bar"><i style="width:${pct}%"></i></div></div><a href="${href}">See what's next »</a></div>`, `<a href="${href}">All milestones (${earned} / ${total}) »</a>`);
  }

  // Mini activity: last 3 days, events + per-game daily totals
  const items = [];
  (p.events || []).forEach(e => {
    const at = new Date(e.at);
    if (e.kind === "friend") items.push({ at, html: `<span class="ev">&#128101;</span><span><b>${esc(p.display_name || p.handle)}</b> is now friends with <a href="/u/${encodeURIComponent(e.handle)}">${esc(e.display_name || e.handle)}</a></span>` });
    if (e.kind === "first_play") { const g = e.name ? { game_id: e.game_id, name: e.name } : null; if (g) items.push({ at, html: `${iconLink(g.game_id, g.name)}<span>Played ${isUnlisted(g.game_id) ? "a game" : gameLink(g.game_id, g.name)}</span>` }); }
  });
  const daysM = new Map();
  if (p.history_visible) (p.recent || []).forEach(r => {
    const d = new Date(r.ended_at), k = dayKey(d);
    if (!daysM.has(k)) daysM.set(k, { at: d, games: new Map() });
    const g = daysM.get(k).games, gk = r.game_id + "|" + r.game_name, cur = g.get(gk) || { id: r.game_id, name: r.game_name, secs: 0, at: d };
    cur.secs += r.duration_s || 0; if (d > cur.at) cur.at = d; g.set(gk, cur);
  });
  daysM.forEach(d => d.games.forEach(g => items.push({ at: g.at, html: `${iconLink(g.id, g.name)}<span>Played ${isUnlisted(g.id) ? "a game" : gameLink(g.id, g.name)} for ${dur(g.secs)}</span>` })));
  items.sort((x, y) => y.at - x.at);
  const ACT_CAP = 12;
  let act = live ? `<div class="ma-day">Now</div><div class="ma-row">${iconLink(pres.game_id, pres.game_name)}<span>${isUnlisted(pres.game_id) ? "Playing a game now" : `Playing ${gameLink(pres.game_id, pres.game_name)} now`}${pres.session_started_at ? ` <span class="ma-tm">for ${since(pres.session_started_at)}</span>` : ""}</span></div>` : "";
  let lastDay = "", shown = live ? 1 : 0, extraAct = 0;
  items.forEach(it => {
    const lbl = dayLabel(it.at);
    const hide = shown >= ACT_CAP;
    if (hide) extraAct++;
    const extra = hide ? ` data-extra="1" hidden` : "";
    act += (lbl !== lastDay ? `<div class="ma-day"${extra}>${lbl}</div>` : "") + `<div class="ma-row"${extra}>${it.html}</div>`;
    lastDay = lbl;
    shown++;
  });
  const moreAct = extraAct ? `<div class="seemore"><a href="#" data-actmore>See more »</a></div>` : "";
  const mini = sec("Recent activity", `<div class="body mact">${act || `<span class="empty">${p.history_visible ? "Nothing in the last few days." : "Activity is visible to friends when shared."}</span>`}${moreAct}</div>`, "", "", "activity");

  const friendStatus = f => {
    if (f.game_name) {
      const ico = f.game_id ? iconLink(f.game_id, f.game_name) : `<span class="gi" title="${esc(f.game_name)}">${initial(f.game_name)}</span>`;
      return `<div class="gm-st">${ico}${friendGameHtml(f.game_id, f.game_name)}</div>`;
    }
    const listen = f.status !== "offline" ? listenOf(f) : "";
    if (listen) return `<div class="gm-st listen" role="img" aria-label="${esc("Listening to " + listen)}" title="${esc(listen)}">${spotifyIco()}<span class="gn">${esc(listen)}</span></div>`;
    const label = f.status === "online" ? "Online" : f.status === "away" ? "Away" : "Offline";
    const cls = f.status === "online" ? "on" : f.status === "away" ? "away" : "off";
    return `<div class="fstate ${cls}">${label}</div>`;
  };
  /* The server sends every friend: show 12, the rest on request. */
  const FRIEND_CAP = 12;
  const fr = Array.isArray(p.friends) ? sec("Friends", `<div class="body">${p.friends.length ? `<div class="flist">${p.friends.map((f, i) => `<div class="fi"${i >= FRIEND_CAP ? " data-extra hidden" : ""}><a href="/u/${encodeURIComponent(f.handle)}">${friendListAvatar(f.avatar, 32, f.handle, f.display_name || f.handle)}</a><div class="who"><a class="nm" href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a>${friendStatus(f)}</div></div>`).join("")}</div>${p.friends.length > FRIEND_CAP ? `<div class="seemore"><a href="#" data-frmore>Show all ${p.friends.length} »</a></div>` : ""}` : `<span class="empty">No friends yet.</span>`}</div>`, self ? `<a href="/friends">See all friends</a>` : `${p.friend_count}`, "", "friends") : "";
  const RIG = [["manufacturer", "Manufacturer"], ["cpu", "Processor"], ["gpu", "Video card"], ["memory", "Memory"], ["storage", "Storage"], ["motherboard", "Motherboard"], ["monitor", "Monitor"], ["headset", "Headset"], ["keyboard", "Keyboard"], ["mouse", "Mouse"], ["mousepad", "Mouse pad"], ["case", "Case"], ["os", "Operating system"]];
  const rig = p.rig ? sec("Gaming rig", `<div class="body"><dl class="rig">${RIG.filter(([k]) => p.rig[k]).map(([k, l]) => `<dt>${l}</dt><dd>${esc(p.rig[k])}</dd>`).join("")}</dl></div>`, self ? `<a href="/settings#rig">Edit</a>` : "")
    : self ? sec("Gaming rig", `<div class="body empty">Show off your setup. <a href="/settings#rig">Add your gaming rig</a>.</div>`) : "";
  wireWowPop();
  root.addEventListener("click", e => {
    const b = e.target.closest("[data-wflav]"); if (!b || !wowToggle) return;
    $$("[data-wflav]", root).forEach(x => x.setAttribute("aria-pressed", x === b ? "true" : "false"));
    const box = $("[data-wowcards]", root); if (!box) return;
    const rows = wowRows(b.dataset.wflav).slice().sort((a, c) => (a.featured || 9) - (c.featured || 9));
    box.innerHTML = rows.slice(0, 6).map(c => wowCard(c)).join("") || `<p class="empty" style="padding:8px 0">No ${b.dataset.wflav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`;
    WOWAV.fill(box, p.handle);
  });
  root.innerHTML = `<div class="pv3">` + head + pendingDelete + welcome + `<div class="g2v"><div class="col">${details}${games}${wowc}${ach}${miniprofile}</div><aside class="col">${mini}${rig}${fr}</aside></div></div>`;
  WOWAV.fill(root, p.handle);
  wireConnIcons(root);
  if (wowc) pullFreshWowCards();
  const jump = subPage && $("#" + subPage, root);
  if (jump) jump.scrollIntoView({ block: "start" });
  $$('a[href="#friends"]', root).forEach(a => a.addEventListener("click", e => { const f = $("#friends", root); if (!f) return; e.preventDefault(); f.scrollIntoView({ behavior: "smooth", block: "center" }); f.classList.add("flash"); setTimeout(() => f.classList.remove("flash"), 1200); }));
  const frMore = $("[data-frmore]", root);
  if (frMore) frMore.addEventListener("click", e => {
    e.preventDefault();
    $$("[data-extra]", frMore.closest("section")).forEach(el => { el.hidden = false; });
    frMore.parentNode.remove();
  });
  const actMore = $("[data-actmore]", root);
  if (actMore) actMore.addEventListener("click", e => {
    e.preventDefault();
    const box = actMore.closest(".mact"); if (!box) return;
    const open = actMore.dataset.open === "1";
    $$("[data-extra]", box).forEach(el => { el.hidden = open; });
    actMore.dataset.open = open ? "0" : "1";
    actMore.textContent = open ? "See more »" : "Show less";
  });
  const rp = $("[data-report-profile]", root);
  if (rp) rp.addEventListener("click", async e => {
    e.preventDefault(); const reason = prompt("Report this profile to the Fraglink moderators. What's wrong? (name, about text, impersonation...)"); if (reason === null) return;
    try { await api("/users/" + encodeURIComponent(p.handle) + "/report", { method: "POST", body: { reason } }); rp.textContent = "Reported. Thanks."; } catch (x) { alert(x.message); }
  });
  const add = $("[data-add]", root), acc = $("[data-accept]", root), more = $("[data-more]", root), rep = $("[data-report]", root);
  if (add) add.addEventListener("click", async () => { if (!token()) return requireLogin(); add.disabled = true; try { await api("/friends/request", { method: "POST", body: { handle: p.handle } }); add.textContent = "Friend request sent"; } catch (e) { add.disabled = false; alert(e.message); } });
  if (acc) acc.addEventListener("click", async () => { acc.disabled = true; try { await api("/friends/respond", { method: "POST", body: { handle: p.handle, accept: true } }); location.reload(); } catch (e) { acc.disabled = false; alert(e.message); } });
  const gbody = $("[data-gbody]", root), gpg = $("[data-gpager]", root);
  if (gbody && gpg) {
    // Sorted and paged on the server. Clicking the active column flips its direction; another
    // column starts in its natural one (Game A→Z, the numbers biggest first, Last played newest).
    const st = { offset: 0, sort: "total", dir: "desc", q: "", filter: "all" };
    const load = async keepPos => {
      const qs = new URLSearchParams({ show: "games", limit: GPAGE, offset: st.offset, sort: st.sort, dir: st.dir, tz: TZ });
      if (st.q) qs.set("q", st.q);
      if (st.filter === "week") qs.set("filter", "week");
      gbody.style.opacity = .5;
      try {
        const r = await api("/users/" + encodeURIComponent(p.handle) + "/profile?" + qs, { keepSession: true });
        await loadIcons(r.games.map(g => g.game_id));
        gbody.innerHTML = r.games.map(gamesRow).join("") || `<tr><td colspan="4" class="empty">No games match.</td></tr>`;
        gpg.innerHTML = r.total > GPAGE ? pagerHtml(st.offset, GPAGE, r.total, st.q) : "";
        const gc = $("[data-gcount]", root); if (gc) gc.textContent = `${r.total} game${r.total === 1 ? "" : "s"} shown`;
        if (keepPos) { const t = gbody.closest("section"); if (t.getBoundingClientRect().top < 0) t.scrollIntoView({ block: "start" }); }
      } catch (x) { gpg.textContent = x.message; }
      gbody.style.opacity = 1;
    };
    gpg.addEventListener("click", e => { const b = e.target.closest("[data-off]"); if (!b) return; e.preventDefault(); st.offset = +b.dataset.off; load(true); });
    const gq = $("#gq", root);
    if (gq) wireSearch(gq, term => { st.q = term; st.offset = 0; load(); });
    $$("[data-gf]", root).forEach(b => b.addEventListener("click", () => {
      st.filter = b.dataset.gf; st.offset = 0;
      $$("[data-gf]", root).forEach(x => x.classList.toggle("on", x === b));
      load();
    }));
    const sortBy = th => {
      const k = th.dataset.gs;
      if (k === st.sort) st.dir = st.dir === "asc" ? "desc" : "asc";
      else { st.sort = k; st.dir = k === "name" ? "asc" : "desc"; }
      st.offset = 0;
      $$("th.srt", root).forEach(x => { const on = x === th; x.classList.toggle("on", on); x.querySelector("i").textContent = on ? (st.dir === "asc" ? " ▴" : " ▾") : ""; x.setAttribute("aria-sort", on ? (st.dir === "asc" ? "ascending" : "descending") : "none"); });
      load();
    };
    $$("th.srt", root).forEach(th => { th.addEventListener("click", () => sortBy(th)); th.addEventListener("keydown", e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); sortBy(th); } }); });
  }
  if (rep) rep.addEventListener("click", async e => {
    e.preventDefault(); const reason = prompt("Report this picture to the Fraglink moderators. What's wrong with it? (optional)"); if (reason === null) return;
    try { await api("/users/" + encodeURIComponent(p.handle) + "/avatar/report", { method: "POST", body: { reason } }); rep.textContent = "Reported. Thanks."; } catch (x) { alert(x.message); }
  });
  $$("[data-copy]", root).forEach(b => b.addEventListener("click", () => { navigator.clipboard && navigator.clipboard.writeText(b.dataset.copy); b.textContent = "Copied"; setTimeout(() => b.textContent = "Copy", 1500); }));
  const share = $("[data-share]", root);
  if (share) share.addEventListener("click", async () => {
    const url = siteBase() + "/u/" + encodeURIComponent(p.handle);
    try { if (navigator.share) await navigator.share({ title: (p.display_name || p.handle) + " on Fraglink", url }); else { await navigator.clipboard.writeText(url); share.textContent = "Link copied"; setTimeout(() => share.textContent = "Share profile", 1500); } }
    catch (e) { /* cancelled */ }
  });
};
function rank(p) { return !p ? 0 : p.status === "online" ? (p.game_name ? 3 : 2) : p.status === "away" ? 1 : 0; }
function friendRow(f, opts) {
  const p = f.presence || {};
  const listen = p.status !== "offline" && !p.game_name ? listenText(p) : "";
  const st = p.status === "online" ? (p.game_name ? "● playing" : "● online") : p.status === "away" ? "away" : "offline";
  const stHtml = listen
    ? listenChip(listen)
    : `<span class="st ${esc(p.status || "")}">${st}</span>`;
  const game = p.status !== "offline" && p.game_name ? `<div class="gm">${iconLink(p.game_id, p.game_name)}${isUnlisted(p.game_id) ? "Playing a game" : gameLink(p.game_id, p.game_name)}</div>` : "";
  const custom = p.status !== "offline" && p.custom_status ? `<div class="gm">${esc(p.custom_status)}</div>` : "";
  return `<div class="fr" data-h="${esc(f.handle)}">${friendListAvatar(f.avatar, 32, f.handle, f.display_name || f.handle)}<div class="who">
    <div class="nm"><span><a href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a>${f.display_name && f.display_name !== f.handle ? ` <small>${esc(f.handle)}</small>` : ""}</span>${stHtml}</div>${game}${custom}</div>
    ${opts && opts.actions ? `<div class="acts">${opts.actions}</div>` : ""}</div>`;
}

/* ----- friends ----- */
pages.friends = async () => {
  if (!requireLogin()) return;
  const root = $("#friends"), msg = $("#msg");
  const FP = 50, fs = { offset: 0, q: (qs("q") || "").trim().slice(0, 64), show: "all" };
  async function load() {
    let fl, act;
    const qs = new URLSearchParams({ limit: FP, offset: fs.offset, q: fs.q, show: fs.show });
    try { [fl, act] = await Promise.all([api("/friends/page?" + qs), api("/friends/activity?tz=" + encodeURIComponent(TZ)).catch(() => ({ items: [] }))]); }
    catch (e) { if (!token()) return requireLogin(); showErr(msg, e); return; }
    await loadIcons([].concat(fl.friends.map(f => f.presence && f.presence.game_id), act.items.map(i => i.game_id)));
    const btns = `<button class="btn sm" data-act="remove">Remove</button>`;
    const reqIn = fl.incoming.map(r => `<div class="fr" data-h="${esc(r.handle)}">${friendListAvatar(r.avatar, 32, r.handle, r.display_name || r.handle)}<div class="who"><div class="nm"><a href="/u/${encodeURIComponent(r.handle)}">${esc(r.display_name || r.handle)}</a></div><div class="gm">wants to be friends${r.message ? ` — “${esc(r.message)}”` : ""}</div></div>
      <div class="acts"><button class="btn sm dl" data-act="accept">Accept</button><button class="btn sm" data-act="decline">Decline</button><button class="btn sm" data-act="block">Block</button></div></div>`).join("");
    const reqOut = fl.outgoing.map(r => `<div class="fr" data-h="${esc(r.handle)}">${friendListAvatar(r.avatar, 32, r.handle, r.display_name || r.handle)}<div class="who"><div class="nm"><a href="/u/${encodeURIComponent(r.handle)}">${esc(r.display_name || r.handle)}</a></div><div class="gm">request sent ${dateFmt.format(new Date(r.created_at))}</div></div>
      <div class="acts"><button class="btn sm" data-act="cancel">Cancel</button></div></div>`).join("");
    let feed = "", last = "";
    act.items.slice(0, 20).forEach(i => {
      const d = actDay(i); if (d !== last) { feed += `<div class="day">${d}</div>`; last = d; }
      feed += `<div class="ev">${iconLink(i.game_id, i.game_name)}<p><a href="/u/${encodeURIComponent(i.handle)}">${esc(i.display_name || i.handle)}</a> ${actText(i)}</p></div>`;
    });
    root.innerHTML = `<div class="grid"><div class="col">
      ${fl.incoming.length ? `<section class="panel"><h2>${htab(`Friend requests (${fl.incoming_count})`)}</h2><div>${reqIn}</div></section>` : ""}
      <section class="panel"><h2>${htab(`Friends (${fl.all})`, fl.all ? `<span class="more" style="text-transform:none">${fl.online} online</span>` : "")}</h2>
        ${fl.all > 0 ? `<div class="lbar" style="padding:0 10px">${searchBox("Find a friend", "fr-q")}<select class="t sm" data-fshow aria-label="Show"><option value="all">Everyone</option><option value="online">Online</option><option value="offline">Offline</option></select></div>` : ""}
        <div data-flist>${fl.friends.length ? fl.friends.map(f => friendRow(f, { actions: btns })).join("") : `<div class="body empty">${fs.q ? `No friends match “${esc(fs.q)}”. <a href="#" data-fclear>Clear search</a> · <a href="/u/${encodeURIComponent(fs.q)}">Look up “${esc(fs.q)}”</a>` : fl.all ? (fs.show === "online" ? "Nobody's online right now." : "Everyone's online.") : "No friends yet. Add someone by their Fraglink username."}</div>`}</div>
        <div data-fpager>${fl.total > FP ? pagerHtml(fs.offset, FP, fl.total, fs.q) : ""}</div></section>
      ${fl.outgoing.length ? `<section class="panel"><h2>${htab(`Sent requests (${fl.outgoing_count})`)}</h2><div>${reqOut}</div></section>` : ""}
    </div><aside class="col">
      <section class="panel"><h2>${htab("Add a friend")}</h2><div class="body"><form ${FA} class="f" id="addf"><label>Username<input type="text" name="handle" maxlength="20" required placeholder="their Fraglink username" autocomplete="off"></label><label>Personal message <small>(optional)</small><textarea name="message" maxlength="200" rows="3" placeholder="Add me to your friends list"></textarea></label><div class="row"><button class="btn">Send request</button></div></form></div></section>
      <section class="panel"><h2>${htab("Friends' activity")}</h2><div>${feed || `<div class="body empty">Nothing in the last 7 days.</div>`}</div></section>
      ${fl.blocked.length ? `<section class="panel"><h2>${htab("Blocked")}</h2><div>${fl.blocked.map(h => `<div class="fr" data-h="${esc(h)}"><div class="who">${esc(h)}</div><div class="acts"><button class="btn sm" data-act="unblock">Unblock</button></div></div>`).join("")}</div></section>` : ""}
    </aside></div>`;
    const fq = $("#fr-q"), fsel = $("[data-fshow]");
    if (fq) {
      fq.value = fs.q; fsel.value = fs.show; if (fs.q) { fq.parentNode.querySelector(".sx-clear").hidden = false; }
      let t; wireSearch(fq, () => { clearTimeout(t); t = setTimeout(() => { fs.q = fq.value.trim(); fs.offset = 0; load().then(() => { const n = $("#fr-q"); n.focus(); n.setSelectionRange(n.value.length, n.value.length); }); }, 250); });
      fsel.onchange = () => { fs.show = fsel.value; fs.offset = 0; load(); };
    }
    const fpg = $("[data-fpager]");
    if (fpg) fpg.addEventListener("click", e => { const b = e.target.closest("[data-off]"); if (!b) return; fs.offset = +b.dataset.off; load().then(() => $("[data-flist]").closest("section").scrollIntoView({ block: "start" })); });
    const fcl = $("[data-fclear]"); if (fcl) fcl.addEventListener("click", e => { e.preventDefault(); fs.q = ""; fs.offset = 0; load(); });
    $("#addf").addEventListener("submit", async e => {
      e.preventDefault(); const h = e.target.handle.value.trim().replace(/^@/, ""); if (!h) return;
      const message = (e.target.message && e.target.message.value.trim()) || undefined;
      try { const r = await api("/friends/request", { method: "POST", body: { handle: h, message } });
        showOk(msg, r && r.status === "accepted" ? `You and ${h} are now friends.` : `Friend request sent to ${h}.`); load(); refreshFriendsLive(); }
      catch (x) { showErr(msg, x); }
    });
  }
  root.addEventListener("click", async e => {
    const b = e.target.closest("[data-act]"); if (!b) return;
    const h = b.closest("[data-h]").dataset.h, a = b.dataset.act;
    if ((a === "remove" || a === "block") && !confirm(a === "remove" ? `Remove ${h} from your friends?` : `Block ${h}? They won't be able to send you requests.`)) return;
    b.disabled = true;
    try {
      if (a === "accept" || a === "decline") await api("/friends/respond", { method: "POST", body: { handle: h, accept: a === "accept" } });
      else if (a === "remove" || a === "cancel") await api("/friends/" + encodeURIComponent(h), { method: "DELETE" });
      else if (a === "block") await api("/blocks", { method: "POST", body: { handle: h } });
      else if (a === "unblock") await api("/blocks/" + encodeURIComponent(h), { method: "DELETE" });
      msg.hidden = true; load(); refreshFriendsLive();
    } catch (x) { b.disabled = false; showErr(msg, x); }
  });
  onFriendsLive(() => { if (document.body.dataset.page === "friends") load(); });
  load();
};

/* ----- profile: linked-account icons with popovers ----- */
const CONN_TINT = { steam: "#C7D5E0", bnet: "#38A9FF", discord: "#8895FF", spotify: "#1ED760" };
function connVerified(l) { return !!(l && l.verified && l.provider !== "spotify"); }
function connIconsHtml(linked) {
  const items = (linked || []).filter(l => BRAND[l.provider]);
  if (!items.length) return "";
  return `<div class="conn-icons" data-conn-icons>${items.map((l, i) => {
    const [nm, , path] = BRAND[l.provider];
    const verified = connVerified(l);
    // Spotify's numeric account id is not a name worth showing or reading out.
    const raw = String(l.display || "").trim();
    const who = l.provider === "spotify" && /^\d+$/.test(raw) ? "" : raw;
    const label = `${nm} account${who ? ", " + who : ""}, ${verified ? "verified" : "linked"}`;
    const popId = `conn-pop-${esc(l.provider)}-${i}`;
    return `<div class="conn-ico-wrap"><button type="button" class="conn-ico" data-conn="${esc(l.provider)}" aria-expanded="false" aria-controls="${popId}" aria-label="${esc(label)}" style="--pc:${CONN_TINT[l.provider] || "#C7D5E0"}"><svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="${path}"/></svg></button>
      <div class="conn-pop" id="${popId}" role="dialog" aria-label="${esc(nm)}" hidden>
        <div class="conn-pop-h"><b>${esc(nm)}</b>${verified ? `<span class="conn-ok">✓ Verified</span>` : `<span class="conn-linked">Linked</span>`}</div>
        ${who ? `<div class="conn-pop-name">${esc(who)}</div>` : ""}
        ${l.url ? `<a href="${esc(l.url)}" target="_blank" rel="noopener">View ${esc(nm)} profile ↗</a>` : ""}
      </div></div>`;
  }).join("")}</div>`;
}
function placeConnPop(btn, pop) {
  pop.hidden = false;
  pop.style.left = "0px"; pop.style.right = "auto"; pop.style.top = "calc(100% + 8px)";
  const pad = 8, vw = document.documentElement.clientWidth;
  const br = btn.getBoundingClientRect();
  pop.style.minWidth = Math.max(180, br.width) + "px";
  const pr = pop.getBoundingClientRect();
  let left = 0;
  if (br.left + pr.width > vw - pad) left = Math.min(0, vw - pad - pr.width - br.left);
  if (br.left + left < pad) left = pad - br.left;
  pop.style.left = left + "px";
}
function closeConnPops(except) {
  $$("[data-conn-icons] .conn-ico").forEach(b => {
    if (except && b === except) return;
    b.setAttribute("aria-expanded", "false");
    const pop = document.getElementById(b.getAttribute("aria-controls"));
    if (pop) pop.hidden = true;
  });
}
function wireConnIcons(root) {
  const box = $("[data-conn-icons]", root || document);
  if (!box || box._wired) return;
  box._wired = 1;
  const fine = matchMedia("(hover: hover) and (pointer: fine)");
  const tapUi = () => matchMedia("(max-width:768px)").matches || !fine.matches;
  let hideT = 0;
  const open = btn => {
    clearTimeout(hideT);
    closeConnPops(btn);
    const pop = document.getElementById(btn.getAttribute("aria-controls"));
    if (!pop) return;
    btn.setAttribute("aria-expanded", "true");
    placeConnPop(btn, pop);
  };
  const closeSoon = () => { clearTimeout(hideT); hideT = setTimeout(() => closeConnPops(), 140); };
  $$(".conn-ico", box).forEach(btn => {
    const wrap = btn.closest(".conn-ico-wrap");
    btn.addEventListener("click", e => {
      e.preventDefault(); e.stopPropagation();
      const on = btn.getAttribute("aria-expanded") === "true";
      if (!tapUi()) { open(btn); return; }
      if (on) closeConnPops(); else open(btn);
    });
    btn.addEventListener("focus", () => { if (!tapUi()) open(btn); });
    btn.addEventListener("blur", e => { if (!tapUi() && wrap && !wrap.contains(e.relatedTarget)) closeSoon(); });
    if (wrap) {
      wrap.addEventListener("mouseenter", () => { if (!tapUi()) open(btn); });
      wrap.addEventListener("mouseleave", () => { if (!tapUi()) closeSoon(); });
    }
  });
  document.addEventListener("click", e => { if (!e.target.closest("[data-conn-icons]")) closeConnPops(); });
  document.addEventListener("keydown", e => { if (e.key === "Escape") closeConnPops(); });
  addEventListener("resize", () => closeConnPops());
}

/* ----- settings (tabs) ----- */
const RIG_FIELDS = [["manufacturer", "Manufacturer", "e.g. Custom build, Alienware"], ["cpu", "Processor", "e.g. Ryzen 7 7800X3D"], ["gpu", "Video card", "e.g. RTX 4070"], ["memory", "Memory", "e.g. 32 GB DDR5"], ["storage", "Storage", "e.g. 2 TB NVMe"], ["motherboard", "Motherboard", ""], ["monitor", "Monitor", "e.g. 27\" 1440p 165 Hz"], ["headset", "Headset", ""], ["keyboard", "Keyboard", ""], ["mouse", "Mouse", ""], ["mousepad", "Mouse pad", ""], ["case", "Case", ""], ["os", "Operating system", "e.g. Windows 11"]];
const STYLES = ["Casual", "Weekend warrior", "Competitive", "Completionist", "MMO addict", "Sniper only", "Support main", "Speedrunner", "Explorer", "Clueless"];
const GENRES = ["MMO", "FPS", "Hero shooter", "RPG", "ARPG", "Strategy", "Sim", "Survival", "MOBA", "Co-op", "Racing", "Sports", "Sandbox", "Fighting", "Horror", "Indie"];
const USUALLY_ON = ["Weeknights", "Weekends", "Evenings & weekends", "Mornings", "Afternoons", "Late nights", "Anytime"];
const VOICE_CHAT = ["Discord", "In-game voice", "TeamSpeak", "Discord or in-game", "Text only / no mic"];
const GP_REGIONS = ["OCE (GMT+10/+11)", "NZ (GMT+12/+13)", "NA West (GMT-8)", "NA Mountain (GMT-7)", "NA Central (GMT-6)", "NA East (GMT-5)", "UK (GMT)", "EU West (GMT+1)", "EU East (GMT+2)", "South Asia (GMT+5:30)", "SEA (GMT+8)", "East Asia (GMT+9)", "SA (GMT-3)", "MEA (GMT+3/+4)"];
const GENRE_MAX = 4;
const parseGenres = s => String(s || "").split(",").map(x => x.trim()).filter(Boolean);
const canonGenre = g => GENRES.find(x => x.toLowerCase() === String(g).toLowerCase()) || g;
function genreState(saved) {
  const picked = [];
  parseGenres(saved).forEach(g => { const c = canonGenre(g); if (!picked.some(x => x.toLowerCase() === c.toLowerCase())) picked.push(c); });
  return { picked, extras: picked.filter(g => !GENRES.some(x => x.toLowerCase() === g.toLowerCase())) };
}
function genreValue(picked) { return picked.join(", "); }
function genreChipsHtml(saved) {
  const { picked, extras } = genreState(saved);
  const selected = new Set(picked.map(g => g.toLowerCase()));
  const atMax = picked.length >= GENRE_MAX;
  const chips = GENRES.concat(extras).map(g => {
    const on = selected.has(g.toLowerCase());
    return `<button type="button" class="chip${on ? " on" : ""}" data-genre="${esc(g)}" aria-pressed="${on ? "true" : "false"}"${!on && atMax ? " disabled" : ""}>${esc(g)}</button>`;
  }).join("");
  return `<div class="gchips" data-gchips role="group" aria-label="Genres">${chips}</div><input type="hidden" name="favorite_genres" value="${esc(genreValue(picked))}">`;
}
function prefSelect(name, cur, emptyLabel, options) {
  const extra = cur && !options.includes(cur) ? `<option value="${esc(cur)}" selected>${esc(cur)}</option>` : "";
  return `<select class="t" name="${name}"><option value=""${cur ? "" : " selected"}>${esc(emptyLabel)}</option>${extra}${options.map(o => `<option value="${esc(o)}"${o === cur ? " selected" : ""}>${esc(o)}</option>`).join("")}</select>`;
}
function syncGenreChips(box) {
  if (!box) return;
  const chips = $$("[data-genre]", box), on = chips.filter(c => c.classList.contains("on"));
  const hidden = box.parentNode && box.parentNode.querySelector('input[name="favorite_genres"]');
  if (hidden) hidden.value = genreValue(on.map(c => c.dataset.genre));
  const atMax = on.length >= GENRE_MAX;
  chips.forEach(c => { c.disabled = !c.classList.contains("on") && atMax; });
}
/* Settings > Account > Time zone: every IANA zone the browser knows, grouped by region. */
const ZONES = (() => { let z = []; try { z = Intl.supportedValuesOf("timeZone"); } catch (e) { /* old browser */ }
  if (!z.length) z = ["Africa/Johannesburg", "America/Chicago", "America/Los_Angeles", "America/New_York", "America/Sao_Paulo", "Asia/Kolkata", "Asia/Singapore", "Asia/Tokyo", "Australia/Brisbane", "Australia/Perth", "Australia/Sydney", "Europe/Berlin", "Europe/London", "Pacific/Auckland"];
  return z.includes("UTC") ? z : z.concat("UTC"); })();
const zoneOff = z => { try { const p = new Intl.DateTimeFormat("en", { timeZone: z, timeZoneName: "shortOffset" }).formatToParts(new Date()).find(x => x.type === "timeZoneName"); return p ? p.value.replace("GMT", "UTC") : ""; } catch (e) { return ""; } };
const zoneLabel = z => { const i = z.indexOf("/"); return (i < 0 ? z : z.slice(i + 1)).replace(/_/g, " ").replace(/\//g, " / ") + ` (${zoneOff(z) || "UTC"})`; };
function zoneOptions(cur, term) {
  const t = (term || "").trim().toLowerCase(), groups = new Map();
  const list = cur && !ZONES.includes(cur) ? ZONES.concat(cur) : ZONES;
  list.forEach(z => { const l = zoneLabel(z); if (t && z !== cur && !(z.toLowerCase().includes(t) || l.toLowerCase().includes(t))) return;
    const g = z.includes("/") ? z.split("/")[0] : "Other"; if (!groups.has(g)) groups.set(g, []); groups.get(g).push([z, l]); });
  const auto = `<option value=""${cur ? "" : " selected"}>Automatic (browser): ${esc(TZ ? `${TZ} (${zoneOff(TZ) || "UTC"})` : "not detected, Australia/Sydney")}</option>`;
  return auto + Array.from(groups.keys()).sort().map(g => `<optgroup label="${esc(g)}">${groups.get(g).sort((a, b) => a[1].localeCompare(b[1])).map(([z, l]) => `<option value="${esc(z)}"${z === cur ? " selected" : ""}>${esc(l)}</option>`).join("")}</optgroup>`).join("");
}
const BASE_TABS = [["account", "Account & profile"], ["rig", "Gaming rig"], ["games", "Played games"], ["privacy", "Privacy"], ["notifications", "Notifications"], ["connections", "Connections"], ["security", "Security"]];
pages.settings = async () => {
  if (!requireLogin()) return;
  const root = $("#settings");
  let m;
  try { m = await api("/me"); } catch (e) { if (!token()) return requireLogin(); root.innerHTML = `<div class="alert err">${esc(e.message)}</div>`; return; }
  let u = m.user;
  const keep = () => setSession(token(), Object.assign(me() || {}, { id: u.id, handle: u.handle, display_name: u.display_name, email: u.email, avatar: u.avatar, email_verified: u.email_verified, mail_live: u.mail_live, staff_role: u.staff_role || null, timezone: u.timezone || null }));
  keep(); renderHeader(); verifyBar();
  const tabs = () => {
    const t = BASE_TABS.slice();
    if (u.has_wow) { const i = t.findIndex(x => x[0] === "games"); t.splice(i + 1, 0, ["wow", "World of Warcraft"]); }
    return t;
  };
  const tab = () => { const t = location.hash.replace("#", "").split("/")[0]; if (t === "gaming-preferences") return "account"; return tabs().some(x => x[0] === t) ? t : "account"; };
  const row = (label, html, hint) => `<label>${label}</label><div>${html}${hint ? `<div class="sub">${hint}</div>` : ""}</div>`;
  const msg = `<div class="alert" hidden data-msg></div>`;
  const ok = (el, t) => showOk($("[data-msg]", el), t), bad = (el, e) => showErr($("[data-msg]", el), e);

  function accountTab() {
    const verified = u.email ? (u.email_verified ? `<span style="color:var(--online)">✓ confirmed</span>` : `<span style="color:var(--away)">not confirmed</span> · ${u.mail_live ? `<a href="#" data-resend>Send the link again</a>` : `<span class="dimt">confirmation emails aren't switched on yet</span>`}`) : `<span class="empty">none</span>`;
    const canUp = u.avatar_upload_allowed;
    return `<h3>${htab("Profile picture")}</h3>${msg}<div class="frm">
      ${row("Current", `<div class="avsizes"><div>${avatar(u.avatar, 184)}<small>184 profile</small></div><div>${avatar(u.avatar, 64)}<small>64 panels</small></div><div>${avatar(u.avatar, 32)}<small>32 lists</small></div></div>`)}
      ${row("Upload", `<div class="row"><input type="file" id="av-file" accept="image/png,image/jpeg,image/webp,image/gif" hidden><button class="btn blue" type="button" data-upload ${canUp ? "" : "disabled"}>Upload a picture…</button><button class="btn" type="button" data-avreset>Reset to default</button></div>`,
        canUp ? "PNG, JPEG, WebP or GIF (first frame), up to 2 MB. Cropped to a square. Keep it clean, pictures can be reported and taken down. 5 changes a day." : esc(u.avatar_upload_block || "Uploads aren't available right now."))}
      ${row("Or pick a preset", `<div class="presets">${PRESET_GLYPHS.map((g, i) => `<button type="button" data-preset="${i}" class="${u.avatar.kind === "preset" && u.avatar.preset === i ? "on" : ""}" title="Preset ${i + 1}">${avatar({ kind: "preset", preset: i }, 48)}</button>`).join("")}</div>`, "Your default colour comes from your account.")}
    </div>
    <h3>${htab("Account")}</h3><form ${FA} data-f="name">${msg}<div class="frm">
      ${row("Username", `<b>${esc(u.handle)}</b> <small style="color:#8a96a3">playfraglink.com/u/${esc(u.handle)}</small>`, "Your sign-in name and profile address. It's permanent; ask staff if it really needs changing.")}
      ${row("Nickname", `<input class="t" name="display_name" maxlength="32" value="${esc(u.display_name || "")}">`, "The name everyone sees, in the app and on the site. Up to 32 characters, 3 changes a day. It can't be someone else's name or look like staff. Leave empty to use your username.")}
      ${row("Email", `${esc(u.email || "")} ${verified}`)}
      ${row("", `<button class="btn dl">Save</button>`)}</div></form>
    <h3>${htab("Time zone")}</h3><form ${FA} data-f="tz">${msg}<div class="frm">
      ${row("Time zone", `<div class="tzpick"><input class="t" type="search" data-tzq placeholder="Search, e.g. London or New York" aria-label="Search time zones" autocomplete="off"><select class="t" name="timezone" aria-label="Time zone">${zoneOptions(u.timezone || "", "")}</select></div>`, "Your week (Hours this week, Past 7 days, leaderboards) and the days and times on the site use this zone, on every device and in the app. Automatic uses this browser's zone.")}
      ${row("", `<button class="btn dl">Save</button>`)}</div></form>
    <h3>${htab("About you")}</h3><form ${FA} data-f="about">${msg}<div class="frm">
      ${row("About me", `<textarea class="t" name="about" maxlength="300">${esc(u.about || "")}</textarea>`, "Up to 300 characters.")}
      ${row("Location", `<input class="t" name="location" maxlength="40" value="${esc(u.location || "")}" placeholder="e.g. Sydney, Australia">`, "Optional. Shown on your profile as typed.")}
      ${row("Country", `<select class="t" name="country"><option value="">(not shown)</option>${COUNTRIES().map(([c, n]) => `<option value="${c}" ${(u.details || {}).country === c ? "selected" : ""}>${esc(n)}</option>`).join("")}</select>`, "Shows a small flag next to your location.")}
      ${row("Real name", `<input class="t" name="real_name" maxlength="40" value="${esc((u.details || {}).real_name || "")}">`, "Optional.")}
      ${row("Gender", `<input class="t" name="gender" maxlength="20" value="${esc((u.details || {}).gender || "")}">`, "Optional, as you'd like it shown.")}
      ${row("Gaming style", `<select class="t" name="gaming_style"><option value="">(none)</option>${STYLES.map(s => `<option ${u.gaming_style === s ? "selected" : ""}>${s}</option>`).join("")}</select>`)}
      ${row("", `<button class="btn dl">Save</button>`)}</div></form>
    <h3 id="gaming-preferences">${htab("Gaming preferences")}</h3><form ${FA} data-f="gprefs">${msg}<div class="frm">
      ${row("Genres", genreChipsHtml(u.favorite_genres), "Pick up to 4. Shown on your profile.")}
      ${row("Usually on", prefSelect("usually_on", u.usually_on || "", "(Not set)", USUALLY_ON), "When you usually play.")}
      ${row("Voice chat", prefSelect("voice_chat", u.voice_chat || "", "(Not set)", VOICE_CHAT))}
      ${row("Region", prefSelect("gaming_region", u.gaming_region || "", "(Use country)", GP_REGIONS), "If set to Use country, your profile Region falls back to your country.")}
      ${row("", `<button class="btn dl">Save</button>`)}</div></form>
    <h3>${htab("Change email")}</h3><form ${FA} data-f="email">${msg}<div class="frm">
      ${row("New email", `<input class="t" type="email" name="new_email" required autocomplete="email">`)}
      ${row("Current password", `<input class="t" type="password" name="current_password" required autocomplete="current-password">`)}
      ${row("", `<button class="btn">Change email</button>`)}</div></form>
    <h3>${htab("Your data")}</h3>${msg}<div class="frm">
      ${row("Download my data", `<button class="btn" type="button" data-export>Download (zip)</button>`, "Everything we store about you: account, sessions, hours, friends, as JSON and CSV. Once an hour.")}
      ${row("Delete my account", `<button class="btn red" type="button" data-delete>Delete account…</button>`, "Signs you out everywhere now and deletes everything after 7 days. Signing in again during those 7 days cancels it.")}
    </div><form ${FA} data-f="delete" hidden>${msg}<div class="frm"><div class="danger" style="grid-column:1/-1">Your profile disappears now and your account and all data are deleted for good after 7 days.</div>
      ${row("Password", `<input class="t" type="password" name="password" required autocomplete="current-password">`)}
      ${u.mfa && u.mfa.enabled ? row("Two-step code", `<input class="t" name="code" required autocomplete="one-time-code">`) : ""}
      ${row("", `<button class="btn red">Delete my account</button>`)}</div></form>`;
  }
  function rigTab() {
    const r = u.rig || {};
    return `<h3>${htab("Gaming rig")}</h3><form ${FA} data-f="rig">${msg}<div class="frm">${RIG_FIELDS.map(([k, l, ph]) => row(l, `<input class="t" name="${k}" maxlength="60" value="${esc(r[k] || "")}" placeholder="${esc(ph)}">`)).join("")}
      ${row("", `<button class="btn dl">Save rig</button>`, "Shown on your profile. Leave everything empty to hide the box.")}</div></form>`;
  }
  async function gamesTab(el) {
    const PG = 50, st = { offset: 0 };
    el.innerHTML = `<h3>${htab("Played games")}</h3>${msg}<div class="empty-v2">Loading…</div>`;
    let first; try { first = await api(`/me/games?limit=${PG}&tz=${encodeURIComponent(TZ)}`); } catch (e) { bad(el, e); return; }
    if (!first.all) { el.innerHTML = `<h3>${htab("Played games")}</h3>${msg}<div class="empty-v2">No games yet. Games show up here after you play with the Fraglink app running.</div>`; return; }
    el.innerHTML = `<h3>${htab("Played games")}</h3>${msg}
      <p class="pg-help">Switch a game off to hide it from your profile, signature image and the home page. It still counts in your own totals.</p>
      <div class="lbar">${searchBox("Search your games", "pg-q")}
        <select class="t sm" data-sort aria-label="Sort"><option value="total">Most played</option><option value="recent">Recently played</option><option value="week">Past 7 days</option><option value="name">Name A–Z</option></select>
        <select class="t sm" data-show aria-label="Show"><option value="all">All games</option><option value="shown">On profile</option><option value="hidden">Hidden</option></select>
        <span class="lcount" data-count></span></div>
      <div class="pg2" data-list></div><div class="empty-v2" data-none hidden></div><div data-pager></div>`;
    const list = $("[data-list]", el), q = $("#pg-q", el), sortSel = $("[data-sort]", el), showSel = $("[data-show]", el), pager = $("[data-pager]", el), none = $("[data-none]", el);
    let rows = [];
    const rowH = x => `<div class="pgr${x.hidden ? " hid" : ""}" data-g="${esc(x.game_id)}"><span class="gico">${icon(x.game_id, x.name)}</span>
        <span class="nm">${esc(x.name)}<small>${hours(x.total_min)} total · ${x.minutes_7d ? hours(x.minutes_7d) + " past 7 days · " : ""}${lastPlayed(x.last_played_at)}</small></span>
        <label class="sw" title="${x.hidden ? "Hidden from your profile" : "Shown on your profile"}"><input type="checkbox" data-show-g ${x.hidden ? "" : "checked"}><i></i><span>${x.hidden ? "Hidden" : "On profile"}</span></label>
        <button class="lnk danger" type="button" data-reset title="Delete all hours for this game">Reset hours</button></div>`;
    const render = async (r, keepPos) => {
      rows = r.games; await loadIcons(rows.map(x => x.game_id));
      list.innerHTML = rows.map(rowH).join("");
      const term = q.value.trim();
      $("[data-count]", el).textContent = `${r.all} game${r.all === 1 ? "" : "s"}${r.hidden ? ` · ${r.hidden} hidden` : ""}`;
      none.hidden = rows.length > 0;
      none.innerHTML = term ? `No games match “${esc(term)}”. <a href="#" data-clear>Clear search</a>` : showSel.value === "hidden" ? "No hidden games." : "No games here.";
      pager.innerHTML = r.total > PG ? pagerHtml(st.offset, PG, r.total, term) : "";
      if (keepPos && el.getBoundingClientRect().top < 0) el.scrollIntoView({ block: "start" });
    };
    const load = async keepPos => {
      const qs = new URLSearchParams({ limit: PG, offset: st.offset, sort: sortSel.value, show: showSel.value, q: q.value.trim() });
      list.style.opacity = .5;
      try { await render(await api("/me/games?" + qs + "&tz=" + encodeURIComponent(TZ)), keepPos); } catch (x) { bad(el, x); }
      list.style.opacity = 1;
    };
    let t; wireSearch(q, () => { clearTimeout(t); t = setTimeout(() => { st.offset = 0; load(); }, 200); });
    sortSel.onchange = showSel.onchange = () => { st.offset = 0; load(); };
    pager.addEventListener("click", e => { const b = e.target.closest("[data-off]"); if (b) { st.offset = +b.dataset.off; load(true); } });
    none.addEventListener("click", e => { if (e.target.closest("[data-clear]")) { e.preventDefault(); q.value = ""; q.dispatchEvent(new Event("input")); q.focus(); } });
    render(first);
    list.addEventListener("change", async e => {
      const c = e.target.closest("[data-show-g]"); if (!c) return; const r = c.closest(".pgr"), x = rows.find(y => y.game_id === r.dataset.g), hidden = !c.checked;
      try { await api("/me/games/hide", { method: "POST", body: { game_id: x.game_id, hidden } }); x.hidden = hidden; r.classList.toggle("hid", hidden); r.querySelector(".sw span").textContent = hidden ? "Hidden" : "On profile"; }
      catch (err) { c.checked = !c.checked; bad(el, err); }
    });
    list.addEventListener("click", async e => {
      const b = e.target.closest("[data-reset]"); if (!b) return; const r = b.closest(".pgr"), x = rows.find(y => y.game_id === r.dataset.g);
      const pw = prompt(`Delete every hour recorded for ${x.name}? This can't be undone.\n\nEnter your password to confirm:`); if (!pw) return;
      try { await api("/me/games/reset", { method: "POST", body: { game_id: x.game_id, password: pw } }); ok(el, `Hours for ${x.name} reset.`); load(); } catch (err) { bad(el, err); }
    });
  }
  function privacyTab() {
    const share = siteBase() + "/u/" + encodeURIComponent(u.handle);
    const pv = u.privacy || {};
    const priv = !u.public_profile;
    const sw = (k, label) => `<label style="display:block;margin:3px 0"><input type="checkbox" data-pv="${k}" ${pv[k] !== false ? "checked" : ""}>${label}</label>`;
    return `<h3>${htab("Privacy")}</h3><form ${FA} data-f="privacy">${msg}<div class="frm">
      ${(() => {
        const dob = (u.details && u.details.birth_date) || null;
        if (dob) {
          return row("Date of birth", `<span>${esc(dob)}</span>${u.is_minor ? ' <span class="muted">(under 18 · private by default)</span>' : ""}`,
            "Your date of birth can't be changed here. Email support@playfraglink.com if it needs a correction.");
        }
        if (!sessionStorage.getItem("fl_dob_prompted")) sessionStorage.setItem("fl_dob_prompted", "1");
        const days = Array.from({length:31},(_,i)=>`<option value="${String(i+1).padStart(2,"0")}">${i+1}</option>`).join("");
        const months = ["January","February","March","April","May","June","July","August","September","October","November","December"].map((n,i)=>`<option value="${String(i+1).padStart(2,"0")}">${n}</option>`).join("");
        const years = Array.from({length:new Date().getFullYear()-1899},(_,i)=>new Date().getFullYear()-i).map(y=>`<option value="${y}">${y}</option>`).join("");
        return row("Date of birth", `<span class="dob"><select name="dob_day" aria-label="Day"><option value="">Day</option>${days}</select><select name="dob_month" aria-label="Month"><option value="">Month</option>${months}</select><select name="dob_year" aria-label="Year"><option value="">Year</option>${years}</select><button class="btn sm" type="button" data-save-dob>Save</button></span>`,
          "Please add your date of birth. You must be at least 13. Under-18 accounts start private; you can switch to public any time. Once saved, only support can correct it.");
      })()}${row("Private profile", `<label><input type="checkbox" name="private_profile" ${priv ? "checked" : ""}>Only my friends can see my profile</label>`, u.is_minor ? "Under-18 accounts start private. You can make your profile public any time; everyone will be able to see it." : "Your profile is public by default. Private: everyone else just sees your name and picture, you're left out of the home page and game page lists, and your signature image is switched off.")}
      ${row("Show on my profile", `${sw("now_playing", "Now Playing (the game I'm in right now)")}${sw("games", "Games &amp; hours")}<label style="display:block;margin:3px 0"><input type="checkbox" name="share_activity" ${u.share_activity ? "checked" : ""}>Activity (recent play history)</label><label style="display:block;margin:3px 0"><input type="checkbox" name="show_friends" ${u.show_friends ? "checked" : ""}>Friends list</label>${sw("rig", "Gaming rig")}${sw("name_history", "Previous nicknames (\"Previously known as\")")}`, "Hiding Now Playing also keeps you off the home page Now Playing list and your signature image. Your friends still see your status in the app; pick Invisible there to hide it.")}
      ${u.adult_settings ? row("18+ games", `<label style="display:block;margin:3px 0"><input type="checkbox" name="show_adult_games" ${u.show_adult_games && !u.is_minor ? "checked" : ""}${u.is_minor ? " disabled" : ""}>Show 18+ games</label><label style="display:block;margin:3px 0"><input type="checkbox" name="show_adult_publicly" ${u.show_adult_publicly && !u.is_minor ? "checked" : ""}${u.is_minor ? " disabled" : ""}>Display my 18+ games publicly</label>`, u.is_minor ? "18+ settings are for players aged 18 or over." : "Both are off unless you turn them on. The first shows you other players' 18+ games, if they display them. The second lets players who show 18+ games see yours. You always see your own.") : ""}
      ${row("Personal details", `${sw("about", "About me")}${sw("location", "Location &amp; country")}${sw("gaming_style", "Gaming style")}${sw("gaming_preferences", "Gaming preferences")}${sw("real_name", "Real name")}${sw("gender", "Gender")}${sw("age", "Age")}`)}
      ${row("Achievements", `${sw("achievements", "Show my achievements")}`, "Needs Games &amp; hours shown.")}
      ${FEATURES.wow_characters ? row("WoW characters", `${sw("wow_characters", "Show my WoW characters and /played")}`, "Cards for each character from the Fraglink /played addon. You can also hide single characters on your profile.") : ""}
      ${row("Connected accounts", `${sw("connection_names", "Show connected account names")}`, "Off: visitors still see your Steam, Battle.net and Discord icons with the verified tick, but not your account names or links. You always see your own.")}
      ${row("In the app", `<span class="sub">Whether friends see the game you're in right now (and friends of friends) is set per PC in the desktop app: Options &gt; Privacy. The switches on this page show there too.</span>`)}
      ${row("Leaderboards", `${sw("leaderboards", "Show me in Top players on the home page and game pages")}`, "Needs Games &amp; hours shown.")}
      ${row("Your link", `<div class="share"><input class="t" readonly value="${esc(share)}"><button class="btn sm" type="button" data-copy="${esc(share)}">Copy</button></div>`)}
      ${!priv ? row("Signature image", `${sigPreview(u.handle)}<div class="share" style="margin-top:6px"><input class="t" readonly value="${esc(sigUrl(u.handle))}"><button class="btn sm" type="button" data-copy="${esc(sigUrl(u.handle))}">Copy</button></div>`, "Paste the image link into forum signatures. It refreshes within about 30 seconds. New accounts show a default card until you have hours.") : ""}
      </div></form>`;
  }
  function notificationsTab() {
    const n = u.notify_prefs || {};
    const cb = (k, t) => `<label style="display:block;margin:2px 0"><input type="checkbox" name="${k}" ${n[k] ? "checked" : ""}>${t}</label>`;
    return `<h3>${htab("Notifications")}</h3><form ${FA} data-f="notify">${msg}<div class="frm">
      ${row("Email", cb("signin_email", "New sign-in to my account") + cb("friend_request_email", "Someone sends me a friend request") + cb("news_email", "Fraglink news (a few times a year)"), u.mail_live ? "" : "Email delivery isn't switched on yet. Your choices are saved for when it is.")}
      ${row("Desktop app", cb("friend_request_client", "Friend requests") + cb("friend_online_client", "A friend comes online or starts a game"), "The same switches as Options > General in the desktop app; a change here shows there next time you open Options.")}
      </div></form>`;
  }
  async function connectionsTab(el) {
    el.innerHTML = `<h3>${htab("Connections")}</h3><div data-conn>${msg}<div class="empty-v2">Loading…</div></div>`;
    const box = $("[data-conn]", el);
    const q = new URLSearchParams(location.search), NAMES = { steam: "Steam", discord: "Discord", bnet: "Battle.net" };
    let c;
    try { c = await api("/connect"); } catch (x) { return bad(box, x); }
    const card = (p, logo, blurb) => {
      const v = c[p] || {}, l = v.linked;
      if (!l && !v.off && !v.available) return ""; // not built yet: hide rather than show a "Coming soon" stub
      const right = l
        ? `${p === "steam" && v.import ? `<button class="btn sm" type="button" data-import>Import hours</button> ` : ""}${p === "bnet" && u.has_wow ? `<a class="btn sm" href="/settings#wow">Manage WoW</a> ` : ""}<button class="btn sm" type="button" data-unlink="${p}">Unlink</button>`
        : v.off ? `<span class="btn sm" aria-disabled="true">Turned off for now</span>` : v.available ? `<button class="btn sm blue" type="button" data-link="${p}">${p === "steam" ? "Sign in through Steam" : "Link " + NAMES[p]}</button>` : `<span class="btn sm" aria-disabled="true">Coming soon</span>`;
      const who = l ? `${p === "steam" ? `<a href="https://steamcommunity.com/profiles/${esc(l.uid)}" rel="noopener">${esc(l.display || l.uid)}</a>` : `<b>${esc(l.display || l.uid)}</b>`} ${l.verified ? `<span class="vbadge">✓ Verified</span>` : `<span class="sub">(not verified)</span>`}${l.last_sync_at ? `<div class="sub">Last imported ${fullDate.format(new Date(l.last_sync_at))}${l.sync_status === "private" ? " · Steam game details were private" : ""}</div>` : ""}${p === "bnet" ? (v.wow_imported_at ? `<div class="sub">Last imported ${fullDate.format(new Date(v.wow_imported_at))}</div>` : `<div class="sub"><a href="/connect/battlenet">No /played upload yet</a></div>`) : ""}`
        : `<span class="sub">${blurb}</span>`;
      return `<div class="conn"><span class="cl cl-${p}">${logo}</span><div style="flex:1"><b style="display:block">${NAMES[p]}</b>${who}</div><div>${right}</div></div>`;
    };
    box.innerHTML = msg + `<div style="padding:0 14px">
      ${card("steam", `<img src="/assets/brand-steam.svg" alt="" width="22" height="22">`, c.steam && c.steam.import ? "Verify your Steam account and import your Steam hours." : "Verify your Steam account. It shows as a badge on your profile.")}
      ${card("discord", `<img src="/assets/brand-discord.svg" alt="" width="22" height="22">`, "Show your Discord name on your profile.")}
      ${card("bnet", `<img src="/assets/brand-battlenet.svg" alt="" width="22" height="22">`, "Show your BattleTag on your profile.")}
      ${c.bnet && c.bnet.needs_reconnect ? `<div class="conn-sub"><span class="sub warn">Reconnect Battle.net to verify characters.</span> ${u.has_wow ? `<a href="/settings#wow">Manage WoW</a>` : ""}</div>` : ""}
      <div class="conn"><span class="cl cl-spotify"><svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path fill="#1db954" d="${SPOTIFY_PATH}"/></svg></span><div style="flex:1"><b style="display:block">Spotify</b>
        <span class="sub">Link your Spotify profile. Listening status comes automatically from the desktop app, no Spotify login needed.</span>
        <form data-spotify style="margin-top:8px;display:flex;flex-wrap:wrap;gap:8px;align-items:center">
          <input class="t" name="url" aria-label="Spotify profile URL" maxlength="120" placeholder="Username or open.spotify.com/user/…" value="${esc((me() && me().spotify_url) || u.spotify_url || "")}" style="min-width:220px;flex:1">
          <label class="sub"><input type="checkbox" name="show" ${u.show_spotify_status === false ? "" : "checked"}> Show listening status</label>
          <button class="btn sm blue" type="submit">Save Spotify</button>
        </form></div></div>
      <p class="sub" style="padding:8px 0">Verified accounts show as badges on your profile. You're sent to the provider's own sign-in page; Fraglink never sees your password there.</p></div>`;
    if (q.get("connected")) { ok(box, `${NAMES[q.get("connected")] || "Account"} linked.`); history.replaceState(null, "", "/settings#connections"); }
    else if (q.get("connect_error")) { bad(box, new Error(q.get("connect_error") === "expired" ? "That link expired. Try again." : q.get("connect_error") === "cancelled" ? "Linking was cancelled." : q.get("connect_error"))); history.replaceState(null, "", "/settings#connections"); }
    box.onclick = async e => {
      const b = e.target.closest("button"); if (!b || b.type === "submit") return;
      try {
        if (b.dataset.link) { b.disabled = true; const r = await api(`/connect/${b.dataset.link}/start`, { method: "POST" }); location.href = r.url; }
        else if (b.dataset.unlink) { if (!confirm(`Unlink ${NAMES[b.dataset.unlink]}?`)) return; await api(`/connect/${b.dataset.unlink}`, { method: "DELETE" }); connectionsTab(el); }
        else if (b.matches("[data-import]")) { b.disabled = true; const r = await api("/steam/sync", { method: "POST" }); await connectionsTab(el); ok($("[data-conn]", el), `Imported ${r.games} games.`); }
      } catch (x) { b.disabled = false; bad(box, x); }
    };
    const sf = $("[data-spotify]", box);
    if (sf) sf.onsubmit = async e => {
      e.preventDefault();
      try {
        const r = await api("/me/spotify", { method: "POST", body: { url: sf.url.value, show_spotify_status: sf.show.checked } });
        if (me()) Object.assign(me(), { spotify_url: r.spotify_url, show_spotify_status: r.show_spotify_status });
        u.spotify_url = r.spotify_url; u.show_spotify_status = r.show_spotify_status;
        ok(box, r.spotify_url ? "Spotify profile saved." : "Spotify profile cleared.");
      } catch (x) { bad(box, x); }
    };
  }
  async function securityTab(el) {
    const mf = u.mfa || {};
    el.innerHTML = `<h3>${htab("Password")}</h3><form ${FA} data-f="pw">${msg}<div class="frm">
      ${row("Current password", `<input class="t" type="password" name="current_password" required autocomplete="current-password">`)}
      ${row("New password", `<input class="t" type="password" name="new_password" required minlength="10" maxlength="128" autocomplete="new-password">`)}
      ${row("New password again", `<input class="t" type="password" name="new_password2" required minlength="10" maxlength="128" autocomplete="new-password">`)}
      ${row("", `<button class="btn">Change password</button>`, "Every other device is signed out.")}</div></form>
      <h3>${htab("Two-step sign-in")}</h3><div data-mfa>${msg}<div class="frm">${mf.enabled
        ? row("Status", `<b style="color:var(--online)">On</b> · ${mf.backup_codes_left} backup code${mf.backup_codes_left === 1 ? "" : "s"} left`) +
          row("Password", `<input class="t" type="password" name="password" autocomplete="current-password">`) + row("Code", `<input class="t" name="code" autocomplete="one-time-code" placeholder="6-digit code or backup code">`) +
          row("", `<button class="btn" type="button" data-mfa-codes>New backup codes</button> <button class="btn red" type="button" data-mfa-off>Turn off</button>`)
        : row("Status", `Off`, "Ask for a code from an authenticator app (Google Authenticator, Microsoft Authenticator, 1Password, Authy...) when you sign in on the website or the app.") +
          row("Password", `<input class="t" type="password" name="password" autocomplete="current-password">`) + row("", `<button class="btn blue" type="button" data-mfa-setup>Set up two-step sign-in</button>`)}</div><div data-mfa-step></div></div>
      <h3>${htab("Where you're signed in")}</h3><div data-sess>${msg}<div class="empty-v2">Loading…</div></div>`;
    loadSessions(el);
  }
  async function loadSessions(el) {
    const box = $("[data-sess]", el);
    let s; try { s = await api("/me/sessions"); } catch (e) { bad(box, e); return; }
    box.innerHTML = `${msg}${s.sessions.map(x => `<div class="sess" data-id="${esc(x.id)}"><div class="d"><b>${esc(x.device)}</b>${x.current ? `<span class="cur">This browser</span>` : ""}<small>${x.kind === "device" ? "Desktop app" : "Website"} · ${x.location ? esc(x.location) + " · " : ""}${x.ip ? esc(x.ip) + " · " : ""}signed in ${fullDate.format(new Date(x.created_at))} · last active ${since(x.last_used_at)} ago</small></div>${x.current ? "" : `<button class="btn sm" type="button" data-revoke>Sign out</button>`}</div>`).join("")}
      <div style="padding:10px 14px"><button class="btn red" type="button" data-revoke-all>Log out of all other devices</button></div>
      <div class="note" style="padding:0 14px 10px">Countries are a rough guess, looked up on our own server. <a href="https://db-ip.com" target="_blank" rel="noopener">IP Geolocation by DB-IP</a>. Signed-out sign-ins are removed after 30 days, and desktop apps unused for 180 days are signed out.</div>`;
  }

  function render() {
    const t = tab();
    root.innerHTML = `<section class="head"><div><h1>Account settings</h1><div class="sub">Your profile, gaming rig, privacy, notifications and linked accounts.</div></div></section><nav class="tabs">${tabs().map(([k, l]) => `<a href="#${k}" class="${k === t ? "on" : ""}">${l}</a>`).join("")}</nav><div class="tabpane" id="pane"></div>`;
    const el = $("#pane");
    if (t === "account") { el.innerHTML = accountTab(); if (location.hash === "#gaming-preferences") { const g = document.getElementById("gaming-preferences"); if (g) g.scrollIntoView({ block: "start" }); } }
    else if (t === "rig") el.innerHTML = rigTab();
    else if (t === "games") gamesTab(el);
    else if (t === "wow") { el.dataset.embed = "1"; el.classList.add("bn"); wowManager(el); }
    else if (t === "privacy") el.innerHTML = privacyTab();
    else if (t === "notifications") el.innerHTML = notificationsTab();
    else if (t === "connections") connectionsTab(el);
    else if (t === "security") securityTab(el);
  }
  async function refresh() { u = (await api("/me")).user; keep(); renderHeader(); }
  window.addEventListener("hashchange", render);
  root.addEventListener("input", e => {
    if (!e.target.matches || !e.target.matches("[data-tzq]")) return;
    const sel = e.target.parentNode.querySelector("select[name=timezone]"); if (!sel) return;
    sel.innerHTML = zoneOptions(sel.value, e.target.value);
  });
  root.addEventListener("click", e => {
    const chip = e.target.closest("[data-genre]");
    if (!chip || chip.disabled) return;
    const box = chip.closest("[data-gchips]"); if (!box) return;
    const on = chip.classList.contains("on");
    if (!on && $$("[data-genre].on", box).length >= GENRE_MAX) return;
    chip.classList.toggle("on", !on);
    chip.setAttribute("aria-pressed", !on ? "true" : "false");
    syncGenreChips(box);
  });
  root.addEventListener("submit", async e => {
    const f = e.target.closest("form[data-f]"); if (!f) return; e.preventDefault();
    const k = f.dataset.f, v = n => f.elements[n] ? f.elements[n].value : undefined;
    try {
      if (k === "name") { const r = await api("/me/display_name", { method: "POST", body: { display_name: v("display_name") } }); u.display_name = r.display_name; keep(); renderHeader(); ok(f, r.changes_left == null ? "Saved." : `Saved. ${r.changes_left} more change${r.changes_left === 1 ? "" : "s"} today.`); }
      else if (k === "about" || k === "rig" || k === "gprefs") {
        const rig = Object.assign({}, u.rig || {}); if (k === "rig") RIG_FIELDS.forEach(([n]) => { rig[n] = v(n); });
        const body = { about: k === "about" ? v("about") : u.about, location: k === "about" ? v("location") : u.location, gaming_style: (k === "about" ? v("gaming_style") : u.gaming_style) || null, rig };
        if (k === "about") {
          Object.assign(body, { country: v("country"), real_name: v("real_name"), gender: v("gender") });
        }
        if (k === "gprefs") {
          Object.assign(body, { favorite_genres: v("favorite_genres"), usually_on: v("usually_on"), voice_chat: v("voice_chat"), gaming_region: v("gaming_region") });
        }
        const r = await api("/me/profile", { method: "POST", body }); Object.assign(u, r); ok(f, "Saved.");
      }
      else if (k === "tz") {
        const r = await api("/me/timezone", { method: "POST", body: { timezone: v("timezone") || null } });
        u.timezone = r.timezone; keep();
        ok(f, r.timezone ? `Saved. Your week and times now use ${zoneLabel(r.timezone)}.` : "Saved. Your week and times follow this browser's time zone.");
      }
      else if (k === "email") { await api("/me/email", { method: "POST", body: { current_password: v("current_password"), new_email: v("new_email").trim() } }); await refresh(); render(); ok($("#pane"), "Email changed. We sent a link to confirm the new address. Can't find it? Check your junk or spam folder."); }
      else if (k === "delete") {
        if (!confirm("Delete your Fraglink account? You'll be signed out everywhere and everything is deleted after 7 days.")) return;
        const r = await api("/me", { method: "DELETE", body: { password: v("password"), code: v("code") } }); clearSession(); location.href = "/?deleted=" + encodeURIComponent(r.delete_after || "1");
      }
      else if (k === "pw") {
        if (v("new_password") !== v("new_password2")) throw new Error("The new passwords don't match.");
        const r = await api("/me/password", { method: "POST", body: { current_password: v("current_password"), new_password: v("new_password") } }); f.reset(); ok(f, `Password changed. ${plural(r.signed_out_other_sessions || 0, "other session")} signed out.`);
      }
    } catch (x) {
      if (x.code === "account_paused") { clearSession(); alert(x.message); location.href = "/"; return; }
      bad(f, x);
    }
  });
  root.addEventListener("change", async e => {
    const f = e.target.closest("form[data-f]");
    if (e.target.id === "av-file") {
      const file = e.target.files[0]; e.target.value = ""; if (!file) return; const pane = $("#pane");
      if (file.size > 2 * 1024 * 1024) return bad(pane, new Error("Images can be up to 2 MB."));
      cropEditor(file, async crop => {
        const q = `?x=${crop.x}&y=${crop.y}&size=${crop.size}`;
        const r = await fetch(API + "/me/avatar" + q, { method: "POST", headers: { Authorization: "Bearer " + token(), "Content-Type": "application/octet-stream" }, body: file });
        const j = await r.json().catch(() => null); if (!r.ok) throw new Error((j && j.message) || "Upload failed (HTTP " + r.status + ").");
        await refresh(); render(); ok($("#pane"), "Picture updated.");
      }).catch(x => bad(pane, x));
      return;
    }
    if (!f) return;
    try {
      if (f.dataset.f === "privacy") {
        const t = e.target;
        // Unchecking "Private profile" = going public. Minors get a short, neutral confirm.
        if (t.name === "private_profile" && !t.checked && u.is_minor) {
          if (!await confirmEqual("Your profile will be visible to everyone. You can switch back any time.")) {
            t.checked = true; return;
          }
        }
        const body = t.dataset.pv ? { privacy: { [t.dataset.pv]: t.checked } } : t.name === "private_profile" ? { public_profile: !t.checked } : { [t.name]: t.checked };
        const r = await api("/me/privacy", { method: "POST", body }); Object.assign(u, r); keep(); render(); ok($("#pane"), "Saved."); }
      else if (f.dataset.f === "notify") { u.notify_prefs = await api("/me/notifications", { method: "POST", body: { [e.target.name]: e.target.checked } }); ok(f, "Saved."); }
    } catch (x) { e.target.checked = !e.target.checked; bad(f, x); }
  });
  root.addEventListener("click", async e => {
    const b = e.target.closest("button,a[data-resend]"); if (!b) return; const pane = $("#pane");
    try {
      if (b.matches("[data-upload]")) $("#av-file").click();
      else if (b.matches("[data-avreset]")) { await api("/me/avatar/reset", { method: "POST" }); await refresh(); render(); ok($("#pane"), "Back to the default picture."); }
      else if (b.matches("[data-preset]")) { await api("/me/avatar/preset", { method: "POST", body: { preset: Number(b.dataset.preset) } }); await refresh(); render(); ok($("#pane"), "Picture updated."); }
      else if (b.matches("[data-resend]")) { e.preventDefault(); if (!u.mail_live) return; await api("/me/verify/resend", { method: "POST" }); ok(pane, "Sent. Check your inbox. Can't find it? Check your junk or spam folder."); }
      else if (b.matches("[data-save-dob]")) {
        const day = $('[name=dob_day]', pane), month = $('[name=dob_month]', pane), year = $('[name=dob_year]', pane);
        if (!day.value || !month.value || !year.value) { alert("Please enter your date of birth."); return; }
        const birth_date = `${year.value}-${month.value}-${day.value}`;
        try {
          const r = await api("/me/profile", { method: "POST", body: { birth_date } });
          Object.assign(u, r); if (r.details) u.details = r.details; keep(); render();
          ok($("#pane"), "Date of birth saved.");
        } catch (x) { alert(x.message); if (x.code === "account_paused") location.href = "/login"; }
      } else if (b.matches("[data-export]")) {
        const r = await fetch(API + "/export.zip?tz=" + encodeURIComponent(TZ), { headers: { Authorization: "Bearer " + token() } });
        if (!r.ok) { const j = await r.json().catch(() => null); throw new Error((j && j.message) || "Export failed (HTTP " + r.status + ")."); }
        const a = document.createElement("a"); a.href = URL.createObjectURL(await r.blob()); a.download = "fraglink-export.zip"; a.click();
      }
      else if (b.matches("[data-delete]")) { $('form[data-f="delete"]').hidden = false; b.disabled = true; }
      else if (b.matches("[data-copy]")) { navigator.clipboard && navigator.clipboard.writeText(b.dataset.copy); b.textContent = "Copied"; }
      else if (b.matches("[data-mfa-setup]")) {
        const box = $("[data-mfa]"), pw = $('[data-mfa] [name="password"]').value;
        const r = await api("/me/mfa/setup", { method: "POST", body: { password: pw } });
        $("[data-mfa-step]").innerHTML = `<div class="frm">${row("1. Scan", `<div class="qr">${r.qr_svg}</div>`, "Scan with your authenticator app.")}${row("Or type this key", `<code style="font-size:14px;letter-spacing:1px">${esc(r.secret)}</code>`, "Time-based, 6 digits.")}
          ${row("2. Enter the code", `<input class="t" name="enable_code" autocomplete="one-time-code" maxlength="6" placeholder="123456"> <button class="btn dl" type="button" data-mfa-enable>Turn on</button>`)}</div>`;
        box.querySelector("[data-msg]").hidden = true;
      }
      else if (b.matches("[data-mfa-enable]")) {
        const r = await api("/me/mfa/enable", { method: "POST", body: { code: $('[name="enable_code"]').value.trim() } });
        await refresh();
        $("[data-mfa]").innerHTML = `${msg}<div class="frm">${row("Status", `<b style="color:var(--online)">On</b>`)}${row("Backup codes", `<div class="mpcodes">${r.backup_codes.map(c => `<span>${esc(c)}</span>`).join("")}</div>`, "Save these somewhere safe. Each one signs you in once if you lose your phone. They won't be shown again.")}${row("", `<button class="btn" type="button" data-reload>Done</button>`)}</div>`;
      }
      else if (b.matches("[data-mfa-off]") || b.matches("[data-mfa-codes]")) {
        const body = { password: $('[data-mfa] [name="password"]').value, code: $('[data-mfa] [name="code"]').value.trim() };
        if (b.matches("[data-mfa-off]")) { await api("/me/mfa/disable", { method: "POST", body }); await refresh(); render(); ok($("#pane"), "Two-step sign-in is off."); }
        else { const r = await api("/me/mfa/backup_codes", { method: "POST", body }); $("[data-mfa-step]").innerHTML = `<div class="frm">${row("New backup codes", `<div class="mpcodes">${r.backup_codes.map(c => `<span>${esc(c)}</span>`).join("")}</div>`, "The old ones no longer work.")}</div>`; }
      }
      else if (b.matches("[data-revoke]")) { const id = b.closest("[data-id]").dataset.id; await api("/me/sessions/" + encodeURIComponent(id), { method: "DELETE" }); b.closest("[data-id]").remove(); }
      else if (b.matches("[data-revoke-all]")) { if (!confirm("Sign out every other browser and desktop app?")) return; const r = await api("/me/sessions/revoke_all", { method: "POST" }); loadSessions(pane); setTimeout(() => ok($("[data-sess]"), `${plural(r.revoked, "session")} signed out.`), 300); }
    } catch (x) { const scope = b.closest("[data-mfa],[data-sess],form") || pane; bad(scope, x); }
  });
  render();
};

/* ---------- unconfirmed email banner (doesn't block anything) ---------- */
function verifyBar() {
  const u = me();
  if (u && u.email_verified) { const old = $(".verify-bar"); if (old) old.remove(); }
  if (!u || !u.email || u.email_verified || $(".verify-bar") || sessionStorage.getItem("fl_vb_closed")) return;
  const d = document.createElement("div"); d.className = "verify-bar";
  d.innerHTML = `<div class="wrap"><span>Please confirm your email address (${esc(u.email)}).${u.mail_live ? "" : " Confirmation emails are switched on soon; you can keep using Fraglink meanwhile."}</span>${u.mail_live ? `<button type="button" data-vb-send>Send the link again</button>` : ""}<button type="button" data-vb-x style="margin-left:auto">Hide</button></div>`;
  d.addEventListener("click", async e => {
    if (e.target.matches("[data-vb-x]")) { sessionStorage.setItem("fl_vb_closed", "1"); d.remove(); }
    if (e.target.matches("[data-vb-send]")) { try { await api("/me/verify/resend", { method: "POST" }); e.target.textContent = "Sent. Can't find it? Check junk or spam."; } catch (x) { e.target.textContent = x.message; } }
  });
  ($(".preview-flag") || $(".top")).after(d);
}

/* ---------- site banner (staff announcements) ---------- */
async function banner() {
  try {
    const r = await fetch(API + "/announcement", { cache: "no-store" });
    if (!r.ok) return;
    const a = (await r.json()).announcement;
    if (!a || sessionStorage.getItem("fl_ann_closed") === String(a.id)) return;
    const d = document.createElement("div");
    d.className = "announce " + (a.style === "warning" ? "warning" : "info");
    const link = a.link ? ` <a href="${esc(a.link)}"${a.link.startsWith("http") ? ' rel="noopener"' : ""}>More</a>` : "";
    d.innerHTML = `<div class="wrap"><span>${esc(a.message)}${link}</span><button type="button" aria-label="Dismiss">×</button></div>`;
    $("button", d).addEventListener("click", () => { sessionStorage.setItem("fl_ann_closed", String(a.id)); d.remove(); });
    const flag = $(".preview-flag") || $(".top");
    flag.after(d);
    // gone right when it ends (same as the app), not only on the next page load
    if (a.ends_at) setTimeout(() => d.remove(), Math.max(0, Math.min(Date.parse(a.ends_at) - Date.now(), 2147483000)));
  } catch (e) { /* no banner */ }
}

/* ---------- admin (staff only; the page itself is a 404 for everyone else) ---------- */
/* ----- news: /news (paged list) and /news/<slug> (one post) ----- */
/* Body text: blank line = new paragraph, single newline = line break, https:// links are clickable. */
function newsBody(t) {
  const link = s => s.replace(/(https:\/\/[^\s<]+[^\s<.,;:!?)\]'"])/g, u => `<a href="${u}" rel="noopener">${u}</a>`);
  return String(t || "").split(/\n{2,}/).map(p => p.trim()).filter(Boolean).map(p => `<p>${link(esc(p)).replace(/\n/g, "<br>")}</p>`).join("");
}
pages.news = async () => {
  const root = $("#news"), slug = decodeURIComponent(location.pathname.replace(/^\/news\/?/, "").replace(/\/$/, ""));
  if (slug) {
    try {
      const d = await api("/news/" + encodeURIComponent(slug)), p = d.post;
      document.title = p.title + " · Fraglink";
      window.flCrumb([[p.title]]);
      if (p.slug !== slug) history.replaceState(null, "", p.url);
      root.innerHTML = `<p class="crumb"><a href="/news">‹ All news</a></p><article class="panel post">${p.image ? `<img class="post-img" ${newsSrc(p.image)} alt="" fetchpriority="high">` : ""}<div class="body">
        <h1>${esc(cleanNewsTitle(p.title))}</h1><div class="sub">${fullDate.format(new Date(p.at))}${p.pinned ? ' · <span class="pin">Pinned</span>' : ""}</div>
        <div class="txt md-content">${(typeof p.body_html === "string" ? p.body_html : newsBody(p.body)) || `<p class="muted">${esc(p.summary)}</p>`}</div>
        ${p.link ? `<p><a class="btn blue" href="${esc(p.link)}"${p.link.startsWith("http") ? ' rel="noopener"' : ""}>${esc(p.link_label || "Read more")}</a></p>` : ""}</div></article>
        <div class="post-nav">${d.newer ? `<a href="${esc(d.newer.url)}">‹ Newer: ${esc(d.newer.title)}</a>` : "<span></span>"}${d.older ? `<a href="${esc(d.older.url)}">Older: ${esc(d.older.title)} ›</a>` : ""}</div>`;
    } catch (x) {
      root.innerHTML = `<p class="crumb"><a href="/news">‹ All news</a></p><div class="panel"><div class="body empty">${x.status === 404 ? "That post doesn't exist or was removed." : esc(x.message)}</div></div>`;
    }
    return;
  }
  const PER = NEWS_PER;
  const load = async pg => {
    const d = await api(newsPath(pg));
    root.innerHTML = `<section class="head"><div><h1>News</h1><div class="sub">Updates from the Fraglink team.</div></div></section>
      <div class="panel"><div class="body nlist">${d.items.length ? d.items.map((n, i) => `<a class="nrow${n.image ? " has-img" : ""}" href="${esc(n.url)}">${n.image ? `<img ${newsSrc(n.image)} alt="" ${i ? 'loading="lazy"' : 'fetchpriority="high"'}>` : ""}<div><small>${fullDate.format(new Date(n.at))}${n.pinned ? ' · <span class="pin">Pinned</span>' : ""}</small><b>${esc(cleanNewsTitle(n.title))}</b>${n.summary ? `<p>${esc(cleanSummary(n.summary))}</p>` : ""}</div></a>`).join("") : `<p class="empty">No news yet.</p>`}</div></div>
      ${d.total > PER ? pagerHtml((d.page - 1) * PER, PER, d.total) : ""}`;
    $$(".pager [data-off]", root).forEach(b => b.addEventListener("click", () => { const p = Number(b.dataset.off) / PER + 1; history.replaceState(null, "", p > 1 ? "?page=" + p : "/news"); load(p); window.scrollTo(0, 0); }));
  };
  try { await load(newsPageNo()); }
  catch (x) { root.innerHTML = `<div class="panel"><div class="body empty">${esc(x.message)}</div></div>`; }
};

pages.admin = async () => {
  if (!token()) return;
  let who;
  try { who = await api("/admin/me", { keepSession: true }); } catch (e) { return; }
  document.title = "Admin · Fraglink";
  window.FL = { api, esc, $, $$, hours, dur, since, fullDate, shortMonthFmt, token, me, showErr, showOk, icon, loadIcons, initial, API };
  const s = document.createElement("script");
  s.src = "/assets/admin.js?v=" + (document.querySelector('script[src*="app.js"]').src.split("v=")[1] || "");
  s.onload = () => window.FLAdmin(who);
  document.head.appendChild(s);
};

/* ---------- feature switches (Admin > Site settings; the server enforces them too) ---------- */
const FEATURES = { signups: true, announcement: true, connect_steam: true, connect_bnet: true, connect_discord: true, friend_requests: true, public_profiles: true, wow_characters: false, maintenance: false };
const LINKS = {};
const featuresReady = fetch(API + "/features", { cache: "no-store" }).then(r => r.ok ? r.json() : null).then(d => { if (d && d.features) Object.assign(FEATURES, d.features); if (d && d.links) Object.assign(LINKS, d.links); }).catch(() => {});
function applyFeatures() {
  document.body.classList.toggle("ff-no-friendreq", !FEATURES.friend_requests);
  document.body.classList.toggle("ff-no-search", !FEATURES.public_profiles);
  const page = document.body.dataset.page, staff = !!(me() && me().staff_role);
  if (FEATURES.maintenance && !staff && page !== "login" && page !== "admin") {
    $("main").innerHTML = `<div class="maint panel"><div class="body"><h1>Down for maintenance</h1><p>We're doing some work on Fraglink. Back soon.</p><p class="muted">News and updates: <a href="https://discord.gg/QbaYRtvADj" rel="noopener">our Discord</a>.</p></div></div>`;
    return false;
  }
  if (!FEATURES.signups && page === "signup") {
    const f = $("#signup"); if (f) f.outerHTML = `<p>Sign-ups are closed for now. Check back soon.</p><p><a href="/login">Already have an account? Sign in</a></p>`;
    return false;
  }
  return true;
}

/* ---------- shared "You are here" breadcrumb (every page except home, which has its own bar) ---------- */
const CRUMBS = { players: [["Players", "/players"]], download: [["Download", "/download"]], games: [["Games", "/games"]], game: [["Games", "/games"]], forgot: [["Sign in", "/login"], ["Forgot password"]], friends: [["Friends", "/friends"]],
  login: [["Sign in"]], news: [["News", "/news"]], privacy: [["Privacy Policy"]], reset: [["Sign in", "/login"], ["New password"]],
  settings: [["Account Settings", "/settings"]], signup: [["Create an account"]], terms: [["Terms of Use"]], profile: [["Profile"]],
  verify: [["Confirm your email"]], wowupload: [["Account settings", "/settings"], ["World of Warcraft", "/settings#wow"], ["Upload /played"]], bnetverify: [["Account settings", "/settings"], ["World of Warcraft", "/settings#wow"], ["Verify characters"]], bnet: [["Account settings", "/settings"], ["World of Warcraft", "/settings#wow"]], faq: [["FAQ", "/faq"]], changelog: [["Changelog", "/changelog"]], contact: [["Contact", "/contact"]], status: [["Status", "/status"]], media: [["Media", "/media"]], admin: [["Admin", "/admin"]], notfound: [["Page not found"]] };
function setCrumb(parts) {
  const nav = document.getElementById("ycrumb"); if (!nav || !parts) return;
  const all = [["Home", "/"], ...parts];
  nav.firstElementChild.innerHTML = `<span class="yl">You are here:</span> <ol>${all.map((p, i) => { const last = i === all.length - 1;
    return `<li${last ? ' aria-current="page"' : ""}>${p[1] && !last ? `<a href="${esc(p[1])}" title="${esc(p[0])}">${esc(p[0])}</a>` : `<span title="${esc(p[0])}">${esc(p[0])}</span>`}</li>`; }).join("")}</ol>`;
  nav.hidden = false;
}
window.flCrumb = extra => setCrumb([...(CRUMBS[document.body.dataset.page] || []), ...extra]);

/* ---------- first data requests ---------- */
const homePath = () => "/home?tz=" + encodeURIComponent(TZ);
const profilePath = handle => "/users/" + encodeURIComponent(handle) + "/profile?limit=" + GPAGE + "&tz=" + encodeURIComponent(TZ);
const NEWS_PER = 10;
const newsPageNo = () => Math.max(1, parseInt(new URLSearchParams(location.search).get("page"), 10) || 1);
const newsPath = pg => `/news?page=${pg}&per=${NEWS_PER}`;
/* The page's own data doesn't depend on the feature switches, so don't queue behind them.
   The server enforces the switches; applyFeatures() still decides what is shown. */
(function startEarly() {
  const page = document.body && document.body.dataset.page;
  const start = (path, opt) => { const p = api(path, opt); p.catch(() => {}); EARLY.set(path, p); };
  if (page === "home") start(homePath());
  else if (page === "news" && /^\/news\/?$/.test(location.pathname)) start(newsPath(newsPageNo()));
  else if (page === "profile") {
    const bits = location.pathname.split("/").filter(Boolean);
    let handle = "";
    try { handle = decodeURIComponent(bits[1] || ""); } catch (e) {}
    if (handle) start(profilePath(handle), { keepSession: true });
  }
})();

/* Homepage "Click to expand": show the full app screenshot in a dialog on top of the page.
   Without JS the link still opens the image itself. */
(() => {
  const link = document.querySelector("a.appshot[data-shotbox]");
  if (!link || typeof HTMLDialogElement !== "function" || !HTMLDialogElement.prototype.showModal) return;
  let box = null, trigger = null;
  const build = () => {
    box = document.createElement("dialog");
    box.className = "shotbox";
    box.setAttribute("aria-label", "Fraglink app screenshot");
    box.innerHTML = `<button type="button" class="shotbox-x" aria-label="Close screenshot"><svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></svg></button><img src="${link.getAttribute("href")}" alt="The Fraglink tray app showing friends online and what they are playing" decoding="async">`;
    box.querySelector(".shotbox-x").addEventListener("click", () => box.close());
    // A click on the backdrop lands on the dialog itself, outside its content box.
    box.addEventListener("click", e => {
      if (e.target !== box) return;
      const r = box.getBoundingClientRect();
      if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) box.close();
    });
    box.addEventListener("close", () => {
      document.documentElement.classList.remove("shotbox-open");
      if (trigger && document.contains(trigger)) trigger.focus({ preventScroll: true });
      trigger = null;
    });
    document.body.appendChild(box);
  };
  link.addEventListener("click", e => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    if (!box) build();
    if (box.open) return;
    trigger = link;
    box.showModal();
    document.documentElement.classList.add("shotbox-open");
    box.querySelector(".shotbox-x").focus({ preventScroll: true });
  });
})();

/* ---------- boot ---------- */
document.addEventListener("DOMContentLoaded", async () => {
  await featuresReady;
  renderHeader();
  if (!applyFeatures()) return;
  const y = $("#year"); if (y) y.textContent = new Date().getFullYear();
  banner();
  setCrumb(CRUMBS[document.body.dataset.page]);
  const f = pages[document.body.dataset.page];
  // Submit buttons in the page HTML start disabled (data-wait) until the page's handlers exist.
  const ready = () => $$("button[data-wait]").forEach(b => { b.disabled = false; b.removeAttribute("data-wait"); });
  if (f) Promise.resolve(f()).catch(e => { console.error(e); }).finally(ready); else ready();
  // keep the header in sync with the real account (handle/display name changes)
  if (token() && document.body.dataset.page !== "settings" && document.body.dataset.page !== "verify") api("/me").then(m => { setSession(token(), { id: m.user.id, handle: m.user.handle, display_name: m.user.display_name, email: m.user.email, staff_role: m.user.staff_role || null, avatar: m.user.avatar, email_verified: m.user.email_verified, mail_live: m.user.mail_live, timezone: m.user.timezone || null }); renderHeader(); verifyBar(); /* saved zone changed (another device, or first visit after sign-in): redraw with it */ if ((m.user.timezone || null) !== SAVED0 && okZone(m.user.timezone || "UTC")) location.reload(); }).catch(() => { if (!token()) { renderHeader(); hideYourActivity(); } });
  else verifyBar();
  if (token()) {
    startFriendsLive();
    onFriendsLive(() => {
      if (document.body.dataset.page !== "home") return;
      const kpi = document.querySelector(".kpi");
      if (kpi) {
        const cells = kpi.querySelectorAll("div");
        // third kpi cell is friends online/total when signed in
        if (cells.length >= 3 && LIVE_FRIENDS.friends != null) {
          const b = cells[2].querySelector("b");
          if (b) b.textContent = LIVE_FRIENDS.online + "/" + LIVE_FRIENDS.friends;
        }
      }
      // refresh the Friends online panel heading count
      $$(".panel").forEach(p => {
        const h2 = p.querySelector("h2");
        if (h2 && /^Friends online/.test(h2.textContent || "")) {
          h2.childNodes[0].textContent = `Friends online (${LIVE_FRIENDS.online})`;
        }
      });
    });
  }
  if (qs("deleted")) { const d = new Date(qs("deleted")); const el = document.createElement("div"); el.className = "verify-bar delete-bar"; el.innerHTML = `<div class="wrap">Your account is scheduled for deletion${isNaN(d) ? "" : " on " + fullDate.format(d)}. Sign in again before then to keep it.</div>`; ($(".preview-flag") || $(".top")).after(el); }
});


// WoW character popup (public profile)
const WOWPOP = (() => {
  const CC = { 1: "#C69B6D", 2: "#F48CBA", 3: "#AAD372", 4: "#FFF468", 5: "#FFFFFF", 6: "#C41E3A", 7: "#0070DD", 8: "#3FC7EB", 9: "#8788EE", 10: "#00FF98", 11: "#FF7C0A", 12: "#A330C9", 13: "#33937F" };
  const L = ["HEAD", "NECK", "SHOULDER", "BACK", "CHEST", "SHIRT", "TABARD", "WRIST"], R = ["HANDS", "WAIST", "LEGS", "FEET", "FINGER_1", "FINGER_2", "TRINKET_1", "TRINKET_2"], W = ["MAIN_HAND", "OFF_HAND"];
  const SN = { HEAD: "Head", NECK: "Neck", SHOULDER: "Shoulder", BACK: "Back", CHEST: "Chest", SHIRT: "Shirt", TABARD: "Tabard", WRIST: "Wrist", HANDS: "Hands", WAIST: "Waist", LEGS: "Legs", FEET: "Feet", FINGER_1: "Ring", FINGER_2: "Ring", TRINKET_1: "Trinket", TRINKET_2: "Trinket", MAIN_HAND: "Main hand", OFF_HAND: "Off hand", RANGED: "Ranged" };
  const DO = ["LFR", "NORMAL", "HEROIC", "MYTHIC"];
  const ago = iso => { const m = Math.round((Date.now() - new Date(iso)) / 60000); return m < 1 ? "just now" : m < 60 ? plural(m, "minute") + " ago" : m < 1440 ? plural(Math.round(m / 60), "hour") + " ago" : plural(Math.round(m / 1440), "day") + " ago"; };
  let box = null, pushed = false, returnUrl = null, resolver = null;
  const close = fromPop => {
    if (!box) return; box.remove(); box = null; document.body.classList.remove("cp-lock"); document.removeEventListener("keydown", key);
    if (!fromPop) { if (pushed) history.back(); else if (returnUrl) history.replaceState(null, "", returnUrl); }
    pushed = false; returnUrl = null;
  };
  const key = e => { if (e.key === "Escape") close(); };
  addEventListener("popstate", () => { if (box) close(true); if (resolver) resolver(); });
  const whp = it => [it.ilvl && "ilvl=" + it.ilvl, it.bonus && it.bonus.length && "bonus=" + it.bonus.join(":"), it.ench && "ench=" + it.ench, it.gems && it.gems.length && "gems=" + it.gems.join(":"), it.pcs && it.pcs.length && "pcs=" + it.pcs.join(":")].filter(Boolean).join("&");
  // Forever items live at wowhead.com/forever and dataEnv=16; Retail Wowhead 404s Forever-only ids.
  const whUrl = it => `https://www.wowhead.com/${it.forever ? "forever/" : ""}item=${Number(it.id)}`;
  const whData = it => [it.forever && "domain=forever", whp(it)].filter(Boolean).join("&");
  const slot = (g, k) => { const it = g[k]; const lk = it && it.id && WH.ok, tag = lk ? "a" : "div"; return it ? `<${tag} class="cp-slot q-${esc((it.quality || "common").toLowerCase())}"${lk ? ` href="${whUrl(it)}" data-wowhead="${esc(whData(it))}" target="_blank" rel="noopener"` : it.id ? ` data-whi="${Number(it.id)}" data-whp="${esc(whp(it))}" data-whenv="${it.forever ? 16 : 1}" role="button" tabindex="0" aria-expanded="false"` : ` title="${esc(it.name)}"`}>${it.icon ? `<img src="/api/v1/wow/icons/${encodeURIComponent(it.icon)}.jpg" alt="" loading="lazy" ${imgOk}>` : `<span class="cp-noi"></span>`}<div><b>${esc(it.name)}</b><small>${esc(SN[k])}${it.ilvl ? " · " + it.ilvl : ""}</small></div></${tag}>` : `<div class="cp-slot cp-empty"><span class="cp-noi"></span><div><b>Empty</b><small>${esc(SN[k])}</small></div></div>`; };
  const raid = r => r.instances.map(i => `<div class="cp-raid"><b>${esc(i.name)}</b><div class="cp-modes">${[...i.modes].sort((a, b) => DO.indexOf(a.difficulty) - DO.indexOf(b.difficulty)).map(m => `<span class="${m.done >= m.total ? "full" : ""}">${esc(m.label)} <b>${m.done}/${m.total}</b></span>`).join("")}</div></div>`).join("");
  const body = (d, c) => {
    const forever = (d.game_id || c.game_id) === "wow_forever";
    if (d.status === "missing") return forever ? "" : `<div class="cp-hd"><div class="cp-who"><h2>${esc(c.name)}</h2></div></div>`;
    const g = {}; (d.gear || []).forEach(x => g[x.slot] = { ...x, forever });
    const col = CC[d.class_id] || "#eef2f6", mp = d.mplus || {}, pv = d.pvp || {}, rd = d.raids || {}, co = d.collections || {}, pr = d.professions || [];
    const stat = (l, v) => `<div class="cp-st"><small>${l}</small><b>${v}</b></div>`;
    const rr = rd.current && rd.current.instances.length ? { t: rd.current.expansion, r: rd.current } : rd.recent && rd.recent.instances.length ? { t: "Most recent progress · " + rd.recent.expansion, r: rd.recent } : null;
    const slots = keys => keys.filter(k => g[k]).map(k => slot(g, k)).join("");
    const sections = [];
    if ((d.gear || []).length) sections.push(`<section><h3>Gear</h3><div class="cp-gear"><div>${slots(L)}</div><div>${slots(R)}</div></div>${W.some(k => g[k]) || g.RANGED ? `<div class="cp-gear cp-w">${slots([...W, "RANGED"])}</div>` : ""}</section>`);
    if ((d.stats || []).length) sections.push(`<section><h3>Stats</h3><div class="cp-two"><table class="cp-tb">${d.stats.filter((_,i) => i % 2 === 0).map(x => `<tr><td>${esc(x.name)}</td><td class="n">${x.percent ? Number(x.value).toFixed(2) + "%" : nf.format(x.value)}</td></tr>`).join("")}</table><table class="cp-tb">${d.stats.filter((_,i) => i % 2 === 1).map(x => `<tr><td>${esc(x.name)}</td><td class="n">${x.percent ? Number(x.value).toFixed(2) + "%" : nf.format(x.value)}</td></tr>`).join("")}</table></div></section>`);
    if (rr) sections.push(`<section><h3>Raid progress</h3><div class="sub cp-rt">${esc(rr.t)}</div>${raid(rr.r)}</section>`);
    if ((mp.runs || []).length) sections.push(`<section><h3>Mythic+</h3><table class="cp-tb">${mp.runs.map(r => `<tr><td>${esc(r.dungeon)}</td><td class="n">+${r.level}</td><td class="n ${r.timed ? "ok" : "dim"}">${r.timed ? "Timed" : "Overtime"}</td></tr>`).join("")}</table></section>`);
    if (pv.honor_level > 0 || pv.honorable_kills > 0 || (pv.rated || []).length) sections.push(`<section><h3>PvP</h3><table class="cp-tb">${pv.honor_level != null ? `<tr><td>Honor level</td><td class="n">${nf.format(pv.honor_level)}</td></tr>` : ""}${pv.honorable_kills != null ? `<tr><td>Honorable kills</td><td class="n">${nf.format(pv.honorable_kills)}</td></tr>` : ""}${(pv.rated || []).map(b => `<tr><td>${esc(b.bracket)}</td><td class="n">${nf.format(b.rating)}</td></tr>`).join("")}</table></section>`);
    if (co.mounts != null || co.pets != null) sections.push(`<section><h3>Collections</h3><table class="cp-tb">${co.mounts != null ? `<tr><td>Mounts</td><td class="n">${nf.format(co.mounts)}</td></tr>` : ""}${co.pets != null ? `<tr><td>Pets</td><td class="n">${nf.format(co.pets)}</td></tr>` : ""}</table></section>`);
    if (pr.length) sections.push(`<section><h3>Professions</h3><table class="cp-tb">${pr.map(x => `<tr><td>${esc(x.name)}${x.tier && x.tier !== x.name ? `<small class="sub"> ${esc(x.tier)}</small>` : ""}</td><td class="n">${x.max ? `${x.skill}/${x.max}` : x.skill != null ? x.skill : ""}</td></tr>`).join("")}</table></section>`);
    const raceSpec = [d.race, d.spec].filter(Boolean).map(esc).join(" ");
    const verLine = [forever ? "Forever" : "Retail", (d.region || c.region || "").toUpperCase()].filter(Boolean).join(" · ");
    return `<div class="cp-hd${d.render ? " has-rd" : ""}" style="--cc:${col}">${d.render ? `<div class="cp-rw" aria-hidden="true"><img class="cp-rd" alt="" hidden></div>` : ""}<div class="cp-who">
      ${WOWAV.image({ ...c, game_id: d.game_id || c.game_id, class: d.class || c.class, race: d.race || c.race, gender: d.gender || c.gender, avatar_src: d.avatar_src }, 'class="cp-avatar" width="64" height="64"')}
      ${d.title ? `<div class="cp-ti">${esc(d.title.replace("{name}", d.name))}</div>` : ""}<h2 class="cp-nm" style="color:${col}">${esc(d.name)}${factionCrest(d.faction || c.faction)}</h2>
      <div class="cp-id">${d.level != null ? `<span class="cp-lv">Level ${esc(d.level)}</span>` : ""}${raceSpec ? ` ${raceSpec}` : ""}${d.class ? ` <span class="cp-cl">${esc(d.class)}</span>` : ""}</div>
      <div class="cp-srv">${d.realm ? `<b class="cp-realm">${esc(d.realm)}</b>` : ""}<span class="cp-ver">${d.realm ? " · " : ""}${esc(verLine)}</span></div>
      ${d.guild ? `<div class="cp-gu">${wowGuildText(d.guild.name, wowGuildArmory(c, d), d.guild.rank != null ? ` · ${d.guild.rank === 0 ? "Guild Master" : "Rank " + d.guild.rank}` : "")}</div>` : ""}
      <div class="cp-sts">${d.ilvl != null ? stat("Item level", nf.format(d.ilvl)) : ""}${d.achievement_points > 0 ? stat("Achievements", nf.format(d.achievement_points)) : ""}${mp.rating != null ? stat("M+ rating", nf.format(Math.round(mp.rating))) : ""}</div></div></div>
      ${sections.length ? `<div class="cp-bd">${sections.join("")}</div>` : ""}
      <div class="cp-ft"><span class="sub">${d.updated_at ? "Updated " + ago(d.updated_at) : ""}</span><div class="cp-actions"><button class="btn sm" type="button" data-copychar>Share</button>${d.armory ? ` <a href="${esc(d.armory)}" target="_blank" rel="noopener">View on Armory ↗</a>` : d.armory_unavailable ? ` <span class="sub">The Armory doesn't list this character yet.</span>` : ""}</div></div>`;
  };
  // Touch devices: tap a gear row to show Wowhead's tooltip for it inline (sanitised), tap again/elsewhere to hide.
  const TT = new Map(), OKT = new Set(["TABLE", "TBODY", "TR", "TD", "TH", "B", "BR", "SPAN", "DIV", "SMALL", "I", "UL", "LI"]);
  const clean = html => { const doc = new DOMParser().parseFromString(`<div>${html}</div>`, "text/html"), out = document.createElement("div");
    const walk = (src, dst) => src.childNodes.forEach(n => { if (n.nodeType === 3) dst.appendChild(document.createTextNode(n.nodeValue));
      else if (n.nodeType === 1) { const t = OKT.has(n.tagName) ? n.tagName : n.tagName === "A" ? "SPAN" : null; if (!t) return; const e = document.createElement(t);
        const c = n.getAttribute("class"); if (c && /^[\w -]+$/.test(c)) e.className = c; if (/^(TD|TH|TABLE)$/.test(t) && n.getAttribute("width") === "100%") e.setAttribute("width", "100%");
        walk(n, e); dst.appendChild(e); } });
    walk(doc.body.firstChild, out); return out; };
  const tipOff = () => { $$(".cp-tip", box).forEach(t => t.remove()); $$(".cp-slot[aria-expanded=true]", box).forEach(r => r.setAttribute("aria-expanded", "false")); };
  const tip = async row => {
    const was = row.getAttribute("aria-expanded") === "true"; tipOff(); if (was) return;
    row.setAttribute("aria-expanded", "true");
    const t = document.createElement("div"); t.className = "cp-tip"; t.textContent = "Loading…"; row.after(t);
    const k = row.dataset.whi + "?" + row.dataset.whp;
    try { if (!TT.has(k)) TT.set(k, fetch(`https://nether.wowhead.com/tooltip/item/${row.dataset.whi}?dataEnv=${Number(row.dataset.whenv) || 1}&locale=0${row.dataset.whp ? "&" + row.dataset.whp : ""}`).then(r => { if (!r.ok) throw 0; return r.json(); }));
      const j = await TT.get(k); if (!t.isConnected) return; t.textContent = ""; t.appendChild(clean(j.tooltip || "")); }
    catch (e) { TT.delete(k); if (t.isConnected) t.textContent = "Couldn't load this item's tooltip."; }
  };
  const open = async (handle, c, options = {}) => {
    if (!c) return; close(true);
    returnUrl = options.returnUrl || location.pathname + location.search + location.hash;
    box = document.createElement("div"); box.className = "cp-bg";
    box.innerHTML = `<div class="cp" role="dialog" aria-modal="true" aria-label="${esc(c.name)}"><button class="cp-x" type="button" aria-label="Close">×</button><div class="cp-in"><p class="empty cp-pad">Loading ${esc(c.name)}…</p></div></div>`;
    document.body.appendChild(box); document.body.classList.add("cp-lock");
    box.onclick = async e => { const copy = e.target.closest("[data-copychar]");
      if (copy) { const link = siteBase() + WOWLINK.path(handle, c); try { await navigator.clipboard.writeText(link); copy.textContent = "Link copied"; setTimeout(() => { if (copy.isConnected) copy.textContent = "Share"; }, 1500); }
        catch (_) { const input = document.createElement("input"); input.value = link; input.readOnly = true; input.setAttribute("aria-label", "Character link"); copy.after(input); input.focus(); input.select(); } return; }
      if (e.target === box || e.target.closest(".cp-x")) return close(); const r = e.target.closest(".cp-slot[data-whi]"); if (r) return tip(r); if (!e.target.closest(".cp-tip")) tipOff(); };
    box.onkeydown = e => { const r = (e.key === "Enter" || e.key === " ") && e.target.closest && e.target.closest(".cp-slot[data-whi]"); if (r) { e.preventDefault(); tip(r); } };
    document.addEventListener("keydown", key);
    const state = { wowpop: 1, wowReturn: returnUrl };
    if (options.deep) history.replaceState(state, "", WOWLINK.path(handle, c));
    else { history.pushState(state, "", WOWLINK.path(handle, c)); pushed = true; }
    $(".cp-x", box).focus();
    const me = box;
    try { const d = await api(`/users/${encodeURIComponent(handle)}/wow/${encodeURIComponent(c.id)}`); if (box !== me) return;
      if (d.status === "missing" && c.game_id === "wow_forever") {
        $(".cp-in", box).innerHTML = body({ name: c.name, level: c.level, class: c.class, race: c.race, region: c.region, realm: wowRealm(c), game_id: "wow_forever", armory_unavailable: true, gear: [], stats: [], avatar_src: c.avatar_src }, { ...c, handle });
        WOWAV.fill(box, handle); WH.scan(); return;
      }
      $(".cp-in", box).innerHTML = body(d, { ...c, handle }); WOWAV.fill(box, handle); WH.scan(); if (typeof syncWowCardFromDetails === "function") syncWowCardFromDetails(c, d);
      const im = $(".cp-rd", box);
      if (im) { const t = localStorage.getItem(TK), r = await fetch(`${API}/users/${encodeURIComponent(handle)}/wow/${encodeURIComponent(c.id)}/render.png`, { headers: t ? { authorization: "Bearer " + t } : {} });
        if (r.ok && box === me) { im.src = URL.createObjectURL(await r.blob()); im.onload = () => URL.revokeObjectURL(im.src); im.hidden = false; } } }
    catch (x) { if (box === me) { if (c.game_id === "wow_forever") { $(".cp-in", box).innerHTML = body({ name: c.name, level: c.level, class: c.class, race: c.race, region: c.region, realm: wowRealm(c), game_id: "wow_forever", armory_unavailable: true, gear: [], stats: [], avatar_src: c.avatar_src }, { ...c, handle }); WOWAV.fill(box, handle); }
      else if (options.deep || x.status === 404) close(); else $(".cp-in", box).innerHTML = `<p class="empty cp-pad">Couldn't load this character.</p>`; } }
  };
  return { open, close, body, setResolver: fn => { resolver = fn; } };
})();

})();

// Home screenshot carousel (V4.2): arrows, thumbnails, arrow keys, swipe. No auto-advance.
(function () {
  const r = document.getElementById("car42"); if (!r) return;
  const s = r.querySelectorAll(".sl"), t = r.querySelectorAll(".th42 button"), caps = Array.from(t, b => b.title);
  let i = 0, x0 = null;
  const go = n => { i = (n + s.length) % s.length; s.forEach((e, k) => e.classList.toggle("on", k === i)); t.forEach((e, k) => { e.classList.toggle("on", k === i); e.setAttribute("aria-current", k === i ? "true" : "false"); });
    r.querySelector(".cap").textContent = caps[i]; r.querySelector(".cnt").textContent = (i + 1) + " / " + s.length; };
  r.querySelector(".car-b.p").onclick = () => go(i - 1);
  r.querySelector(".car-b.n").onclick = () => go(i + 1);
  t.forEach(b => { b.onclick = () => go(+b.dataset.go); });
  r.addEventListener("keydown", e => { if (e.key === "ArrowLeft") go(i - 1); else if (e.key === "ArrowRight") go(i + 1); });
  const st = r.querySelector(".stage");
  st.addEventListener("touchstart", e => { x0 = e.touches[0].clientX; }, { passive: true });
  st.addEventListener("touchend", e => { if (x0 !== null) { const dx = e.changedTouches[0].clientX - x0; if (Math.abs(dx) > 40) go(i + (dx < 0 ? 1 : -1)); } x0 = null; });
  go(0);
})();
