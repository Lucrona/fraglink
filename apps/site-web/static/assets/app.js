/* Fraglink website: plain JS, no build step. Talks to the server's JSON API, signed in by an
   HttpOnly cookie this script can't read. Pages pick their code via <body data-page>. */
(function () {
"use strict";
const API = "/api/v1", TK = "fl_token", UK = "fl_user";
const OB_HIDE = "fl_ob_hide"; // one flag for the browser: no account name in storage
/* Every form posts here if it's ever submitted before its script is ready: never a GET (which
   would put passwords or tokens in the URL and server logs). The server ignores the body. */
const FA = 'method="post" action="/api/v1/form-fallback"';
const TZ = (() => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || ""; } catch (e) { return ""; } })();
const DISCORD = "https://discord.gg/QbaYRtvADj";
const $ = (s, r) => (r || document).querySelector(s);
const $$ = (s, r) => Array.from((r || document).querySelectorAll(s));
const esc = s => String(s == null ? "" : s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const htab = (title, right) => `<span class="tab">${title}</span>${right || ""}`;
/* No inline handlers (the site's Content-Security-Policy blocks them): broken images and a couple
   of buttons are handled here instead, by data attributes. */
document.addEventListener("error", e => {
  const t = e.target;
  if (!t || t.tagName !== "IMG") return;
  if (t.hasAttribute("data-wow-fallback")) { const src = t.getAttribute("data-wow-fallback"); t.removeAttribute("data-wow-fallback"); t.src = src; return; }
  if (t.hasAttribute("data-icon-fallback")) {
    const s = document.createElement("span");
    s.className = ("gi " + (t.className || "")).trim();
    s.textContent = initial(t.getAttribute("data-icon-fallback") || "?");
    t.replaceWith(s);
    return;
  }
  if (t.hasAttribute("data-avatar-fallback")) { t.src = "/assets/mark.svg"; t.removeAttribute("data-avatar-fallback"); return; }
  if (t.hasAttribute("data-orig")) { const src = t.getAttribute("data-orig"); t.removeAttribute("data-orig"); t.src = src; return; }
  if (t.hasAttribute("data-news-fallback")) { t.remove(); return; }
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
/* session:start */
/* Account details live in this page's memory only and are asked from the API on every load;
   nothing about the account is kept in the browser's storage. Older versions did keep some:
   remove it at once, signed in or not, online or not. */
const drop = k => { try { localStorage.removeItem(k); } catch (e) { /* storage blocked */ } };
/* The old onboarding keys had the handle in their name: keep a dismissal, not the name. */
const dropOld = (k, v) => {
  if (v === "1") try { localStorage.setItem(OB_HIDE, "1"); } catch (e) { /* storage full or blocked */ }
  drop(k);
};
drop(UK);
try {
  for (let i = localStorage.length - 1; i >= 0; i--) {
    const k = localStorage.key(i);
    if (k.startsWith("fl_ob_hide:")) dropOld(k, localStorage.getItem(k));
  }
} catch (e) { /* storage blocked */ }
const signedInCookie = () => /(^|;\s*)fl_signed_in=1(;|$)/.test(document.cookie);
/* holds: the account this page has now (its id, "signed-in" until /me answers, else null).
   epoch moves when it's dropped, so answers asked for before then are thrown away. */
let account = null, holds = signedInCookie() ? "signed-in" : null, wasSignedIn = !!holds;
let epoch = 0, leaving = false, heard = null, firstMe = null, wrote = false;
/* Sign-ins announced while the account was unknown: an answer that crossed one may be the
   previous session's. (Every page load announces its account, so it isn't proof of a switch.) */
let signIns = 0;
const onAccount = [];
const me = () => account;
/* null when signed out, else a value that changes with the account (not a secret). */
const token = () => signedInCookie() ? String((account || {}).id || "signed-in") : null;
const pageUser = u => ({ id: u.id, handle: u.handle, display_name: u.display_name, email: u.email, staff_role: u.staff_role || null, avatar: u.avatar, email_verified: u.email_verified, mail_live: u.mail_live, timezone: u.timezone || null });
/* Tells other tabs which account is signed in now (null: none). Nothing is stored. */
const channel = typeof BroadcastChannel === "function" ? new BroadcastChannel("fl_session") : null;
const tell = id => { if (channel) channel.postMessage(id); };
function forget() { account = null; holds = null; firstMe = null; epoch++; }
/* What's on screen belongs to an account that's no longer signed in: hide it and load again. */
function leave() {
  leaving = true;
  forget();
  document.documentElement.style.visibility = "hidden";
  location.reload();
}
function setSession(u) {
  drop(TK);
  const id = String(u.id);
  // an answer for a different account than this page, or another tab, knows of
  if (holds && (holds === "signed-in" ? heard && heard !== id : holds !== id)) leave();
  if (leaving) return;
  account = u; holds = id; wasSignedIn = true;
  onAccount.forEach(fn => fn(u));
  tell(id);
}
function dropCookie() {
  drop(TK);
  document.cookie = "fl_signed_in=; Path=/; Max-Age=0";
  tell(null);
}
function clearSession() { forget(); dropCookie(); }
if (channel) channel.onmessage = e => {
  if (!holds) return;
  if (e.data === null) leave();
  else if (holds === "signed-in") { heard = e.data; signIns++; }
  else if (e.data !== holds) leave();
};
const cookieGone = () => { if (account && !signedInCookie()) leave(); };
document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") cookieGone(); });
/* Whether the API still answers with the account this page has. */
async function stillMine() {
  if (!(holds && signedInCookie())) return false;
  try {
    const r = await fetch(API + "/me", { credentials: "same-origin", cache: "no-store" });
    return r.ok && String((await r.json()).user.id) === holds;
  } catch (e) { return false; } // can't tell whose page this is
}
/* A tab still running the old site may write these back: remove them at once. Its fl_user also
   says who it thinks is signed in; the API has the last word. A removal (newValue null) is
   often just another new tab tidying up, so then only the cookie counts. */
addEventListener("storage", async e => {
  if (e.newValue !== null) {
    if (e.key === UK) drop(UK);
    else if (e.key && e.key.startsWith("fl_ob_hide:")) dropOld(e.key, e.newValue);
  }
  if ((e.key !== UK && e.key !== null) || !holds) return;
  if (!signedInCookie()) { leave(); return; }
  if (e.newValue === null) return;
  if (holds === "signed-in") signIns++;
  await sessionReady;
  let id; try { id = String(JSON.parse(e.newValue).id); } catch (x) { /* not an account */ }
  if (!holds || id === holds) return;
  const at = epoch;
  if (!(await stillMine()) && at === epoch) leave();
});
/* A page brought back from the back/forward cache missed anything said meanwhile. */
addEventListener("pageshow", async e => {
  if (!e.persisted || !wasSignedIn) return;
  const style = document.documentElement.style;
  style.visibility = "hidden";
  if (await stillMine() && !leaving) { style.visibility = ""; return; }
  leave();
});
/* Settles before anything signed-in is asked for. */
const cookieReady = (async () => {
  /* Older versions kept the token in localStorage: swap it for the cookie, then forget it. Any
     other answer (or none) keeps it, to try again on the next page. */
  const old = localStorage.getItem(TK);
  if (old) {
    try {
      const r = await fetch(API + "/auth/cookie-session", { method: "POST", credentials: "same-origin", cache: "no-store",
        headers: { Authorization: "Bearer " + old, "X-Fraglink-CSRF": "1" } });
      if (r.ok || r.status === 401) localStorage.removeItem(TK);
    } catch (e) { /* offline */ }
  }
})().catch(() => {});
/* Settles once the account is here too (or couldn't be had). Signed out, asks nothing. */
const sessionReady = cookieReady.then(async () => {
  if (!signedInCookie()) return;
  if (!holds) { holds = "signed-in"; wasSignedIn = true; }
  const at = epoch;
  try {
    const r = await fetch(API + "/me", { credentials: "same-origin", cache: "no-store" });
    const data = r.ok ? await r.json() : null;
    if (at !== epoch) return;
    if (data) { setSession(pageUser(data.user)); if (!leaving && !wrote) firstMe = data; }
    // nothing of the account has been shown yet, so public answers on their way still count
    // (unless another tab has signed in since: the cookie is the newer one's)
    else if (r.status === 401 && !heard) { holds = null; dropCookie(); }
  } catch (e) { /* offline */ }
}).catch(() => {});
/* session:end */
/* Zone for every day and time shown: the one saved in Settings > Account > Time zone, else the
   browser's (the server resolves weeks the same way, see week.rs `zone`). */
const okZone = z => { if (!z) return false; try { new Intl.DateTimeFormat("en", { timeZone: z }); return true; } catch (e) { return false; } };
let SAVED0 = null, ZONE = TZ || undefined;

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
  await cookieReady;
  const method = opt.method || "GET", h = {};
  if (path === "/me" && method === "GET") {
    await sessionReady; // it has just asked this: use that answer once
    if (firstMe) { const data = firstMe; firstMe = null; return data; }
  }
  const t = token(), at = epoch;
  const ended = () => { const er = new Error("You've been signed out."); er.status = 401; return er; };
  if (leaving) throw ended();
  // the session cookie goes by itself; this header shows the write came from our own script
  if (method !== "GET" && method !== "HEAD") { h["X-Fraglink-CSRF"] = "1"; wrote = true; firstMe = null; }
  if (opt.body !== undefined) h["Content-Type"] = "application/json";
  let r, data, crossed;
  do {
    const sent = signIns;
    try {
      r = await fetch(API + path, { method, headers: h, credentials: "same-origin", cache: "no-store",
        body: opt.body !== undefined ? JSON.stringify(opt.body) : undefined });
    } catch (e) { const er = new Error("Can't reach Fraglink right now. Check your connection and try again."); er.status = 0; throw er; }
    const txt = await r.text(); data = null;
    try { data = txt ? JSON.parse(txt) : null; } catch (e) { data = null; }
    if (at !== epoch) throw ended(); // signed out or switched account while this was on its way
    crossed = !!t && sent !== signIns;
  } while (crossed && method === "GET"); // ask again, with the cookie there is now; a write is never re-sent
  // Only a dead sign-in token signs you out ("unauthorized"). Other 401s are a wrong code or
  // password typed into a form (bad_code, bad_credentials) and must keep the session.
  if (r.status === 401 && t && !crossed && !opt.keepSession && (!data || data.error === "unauthorized")) { clearSession(); leave(); }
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
function durShort(sec) {
  sec = Math.max(0, Math.round(sec || 0));
  const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60);
  if (h >= 1) return h + " h" + (m > 0 ? " " + m + " min" : "");
  return Math.max(1, m) + " min";
}
function since(iso) { return dur((Date.now() - new Date(iso).getTime()) / 1000); }
/* en-AU short September is "Sept" in current CLDR; server-rendered dates (chrono %b) say "Sep".
   Only that whole word changes, so "September" is left alone. */
const sepMonth = s => s.replace(/\bSept\b/g, "Sep");
const shortMonthFmt = opts => { const f = new Intl.DateTimeFormat("en-AU", opts); return { format: d => sepMonth(f.format(d)) }; };
let dayFmt, dateFmt, fullDate, keyFmt, releaseZone, releaseFmt, tFmt;
/* Calendar day ("2026-11-04") of an instant in ZONE; a plain day string from the server is
   already a day (in the same zone) and is kept as is. */
const isDay = d => typeof d === "string" && /^\d{4}-\d{2}-\d{2}$/.test(d);
const dayKey = d => isDay(d) ? d : keyFmt.format(new Date(d));
const dayNo = k => { const [y, m, d] = k.split("-").map(Number); return Date.UTC(y, m - 1, d) / 86400000; };
/* A plain day as a Date at noon UTC, formatted in UTC so it never shifts a day. */
const utcDay = { w: new Intl.DateTimeFormat("en-AU", { weekday: "long", timeZone: "UTC" }), d: shortMonthFmt({ day: "numeric", month: "short", timeZone: "UTC" }), f: shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }) };
const fullDay = d => isDay(d) ? utcDay.f.format(new Date(d + "T12:00:00Z")) : fullDate.format(new Date(d));
const shortDayFmt = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
/* A release timestamp (latest.json pub_date) is dated in ZONE. A browser that reports no zone,
   or bare UTC without the account choosing it, gets the Sydney date the release was made on. */
function useZone(saved) {
  SAVED0 = okZone(saved) ? saved : null;
  ZONE = SAVED0 || TZ || undefined;
  dayFmt = new Intl.DateTimeFormat("en-AU", { weekday: "long", timeZone: ZONE });
  dateFmt = shortMonthFmt({ day: "numeric", month: "short", timeZone: ZONE });
  fullDate = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: ZONE });
  keyFmt = new Intl.DateTimeFormat("en-CA", { year: "numeric", month: "2-digit", day: "2-digit", timeZone: ZONE });
  tFmt = new Intl.DateTimeFormat("en-AU", { hour: "numeric", minute: "2-digit", timeZone: ZONE });
  releaseZone = ZONE && (SAVED0 || !/^(Etc\/)?(UTC|GMT)$/.test(ZONE)) ? ZONE : "Australia/Sydney";
  releaseFmt = shortMonthFmt({ day: "numeric", month: "short", year: "numeric", timeZone: releaseZone });
}
useZone(null);
/* The account's saved zone, once: the first answer comes before any page is drawn. */
let accountZone = false;
onAccount.push(u => { if (!accountZone) { accountZone = true; useZone(u.timezone); } });
const shortDay = d => {
  try {
    if (isDay(d)) return shortDayFmt.format(new Date(d + "T12:00:00Z")).replace(/ /g, " ");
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
  return iso ? dayLabel(iso) : "-";
}
const tableValue = v => (v === "–" || v === "-") ? '<span class="table-empty">' + v + '</span>' : v;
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
function listenStatusHtml(listen) {
  if (!listen) return "";
  return `<span class="listen-st" role="img" aria-label="${esc("Listening to " + listen)}" title="${esc(listen)}">${spotifyIco()}<span class="st-txt line">${esc(listen)}</span></span>`;
}
function listenChip(listen, cls) {
  if (!listen) return "";
  return listenStatusHtml(listen).replace('class="listen-st"', `class="${cls || "listen-st"}"`);
}
function presenceMark(line, pres) {
  if (!line || line.kind === "listen") return "";
  const cls = line.kind === "playing" ? "online" : (pres && pres.status && pres.status !== "offline" ? pres.status : (line.kind === "offline" ? "offline" : ""));
  return cls ? `<span class="dot ${esc(cls)}${line.kind === "playing" ? " now" : ""}"></span>` : "";
}
function presenceHtml(line) {
  if (!line) return "";
  return line.kind === "listen" ? line.html : line.html;
}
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
  if (listen) return { html: listenStatusHtml(listen), title: listen, kind: "listen" };
  const s = p.status === "away" ? "Away" : "Online";
  return { html: `<span class="st-txt">${s}</span>`, title: s, kind: p.status };
}
/* Shared friend presence. Each dot has a visible text label. */
function friendPresence(f) {
  const p = f && f.presence ? f.presence : (f || {});
  const active = p.status === "online" || p.status === "away";
  const playing = p.status === "online" && !!p.game_name;
  const state = p.status === "online" ? "online" : p.status === "away" ? "away" : "offline";
  return { p, active, playing, state };
}
function friendDot(f, corner) {
  const { playing, state } = friendPresence(f);
  const delay = playing ? ' style="--fx-at:' + -(Date.now() % 2000) + 'ms"' : "";
  return '<span class="dot fp-dot ' + state + (playing ? " now" : "") + (corner ? " fp-corner" : "") + '" aria-hidden="true"' + delay + "></span>";
}
function friendDescription(f) {
  const { p, active } = friendPresence(f);
  const line = presenceLine(active ? p : { ...p, status: "offline" }, false);
  if (!active) {
    const lastName = p.game_name ? (isUnlisted(p.game_id) ? "a game" : p.game_name) : "";
    return {
      html: presenceHtml(line) + (lastName ? ' · <span class="fp-last">' + esc(lastName) + "</span>" : ""),
      title: "Offline" + (lastName ? " · Last played " + lastName : ""),
      offline: true
    };
  }
  if (line.kind === "playing") return { html: friendGameHtml(p.game_id, isUnlisted(p.game_id) ? "a game" : p.game_name), title: line.title, offline: false };
  return { html: presenceHtml(line), title: line.title, offline: false };
}

/* Update changed friend rows in place and keep pulses that are already running. */
function morphFriendNode(a, b) {
  if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName) { a.replaceWith(b); return; }
  if (a.nodeType !== 1) { if (a.nodeValue !== b.nodeValue) a.nodeValue = b.nodeValue; return; }
  if (a.classList.contains("fp-dot") && b.classList.contains("fp-dot") && a.className === b.className) return;
  for (const attr of Array.from(a.attributes)) {
    if (!b.hasAttribute(attr.name)) a.removeAttribute(attr.name);
  }
  for (const attr of Array.from(b.attributes)) {
    if (a.getAttribute(attr.name) !== attr.value) a.setAttribute(attr.name, attr.value);
  }
  morphFriendChildren(a, b);
}
function morphFriendChildren(a, b) {
  const old = Array.from(a.childNodes), next = Array.from(b.childNodes);
  next.forEach((n, i) => { if (i < old.length) morphFriendNode(old[i], n); else a.appendChild(n); });
  old.slice(next.length).forEach(n => n.remove());
}
function patchFriendRows(container, html) {
  if (!container) return;
  const t = document.createElement("template");
  t.innerHTML = html;
  const next = Array.from(t.content.children);
  const old = Array.from(container.children);
  const used = new Set();
  const result = next.map((node, i) => {
    const key = node.dataset.fh;
    const found = key !== undefined
      ? old.find(o => !used.has(o) && o.dataset.fh === key && o.nodeName === node.nodeName)
      : (old[i] && !used.has(old[i]) && old[i].nodeName === node.nodeName ? old[i] : null);
    if (!found) return node;
    used.add(found);
    const expanded = found.hasAttribute("data-extra") && !found.hidden;
    morphFriendNode(found, node);
    if (expanded && found.hasAttribute("data-extra")) found.hidden = false;
    return found;
  });
  old.forEach(o => { if (!result.includes(o)) o.remove(); });
  result.forEach((node, i) => {
    const cur = container.children[i];
    if (cur !== node) container.insertBefore(node, cur || null);
  });
}

/* The profile header's status line. */
function heroStatus(pres) {
  const line = presenceLine(pres, true);
  return { line, cls: `status hero-status${line.kind === "listen" ? " listen" : ""}`, title: line.title, html: presenceMark(line, pres) + presenceHtml(line) };
}
/* Recent activity's "Now" row: the wider-screen (retro) and phone layouts word it differently. */
function nowRowHtml(pres, retro) {
  if (!pres || pres.status === "offline" || !pres.game_name) return "";
  const id = pres.game_id, name = pres.game_name, from = pres.session_started_at;
  if (retro) {
    const text = `<span>${isUnlisted(id) ? "Playing a game now" : `Playing ${gameLink(id, name)} now`}${from ? ` <span class="ma-tm">for ${since(from)}</span>` : ""}</span>`;
    return `<div class="ma-day" data-now>Now</div><div class="ma-row" data-now>${iconLink(id, name)}${text}</div>`;
  }
  const text = `<span>${isUnlisted(id) ? "Playing <b>a game</b>" : `Playing <b>${gameLink(id, name)}</b>`}</span>${from ? `<span class="t num">${durShort((Date.now() - new Date(from).getTime()) / 1000)}</span>` : ""}`;
  return `<div class="day ma-day" data-now>Now</div><div class="ai ma-row" data-now>${iconLink(id, name)}${text}</div>`;
}
/* Applies Recent activity's cap (data-cap, which counts the Now row). Rows past it stay in the
   page, hidden, so a Now row that comes or goes only changes which of them show. A day's label
   goes with its first row. Without data-cap every row shows. */
function capActivity(box) {
  const cap = +box.dataset.cap;
  if (!cap) return;
  const more = $("[data-actmore]", box), open = !!more && more.dataset.open === "1";
  let shown = $(".ma-row[data-now]", box) ? 1 : 0, day = null, extra = false;
  $$(".ma-day, .ma-row", box).forEach(el => {
    if (el.matches("[data-now]")) return;
    if (el.classList.contains("ma-day")) { day = el; return; }
    const over = shown++ >= cap;
    extra = extra || over;
    [day, el].forEach(x => { if (x) { x.toggleAttribute("data-extra", over); x.hidden = over && !open; } });
    day = null;
  });
  // the desktop list opens in place; the phone card links to the Activity tab
  if (more) more.parentNode.hidden = !extra;
  const link = !more && $("[data-actlink]", box.closest("section"));
  if (link) link.parentNode.hidden = !extra;
}
/* Brings that row in line with the presence the header shows, and the cap with it. */
function syncNowRows(root, pres, emptyText) {
  $$(".mact", root).forEach(box => {
    const html = nowRowHtml(pres, !!box.closest(".retro") && !box.closest(".live-in"));
    if (box._now === html) return;
    box._now = html;
    const old = $$("[data-now]", box), links = old.flatMap(el => $$("a", el)), at = links.indexOf(document.activeElement);
    // Only the duration changed: keep the row.
    if (html && old.length === 2) {
      const t = document.createElement("template");
      t.innerHTML = html;
      const next = Array.from(t.content.children);
      const oldTime = old[1].querySelector(".t.num"), nextTime = next[1] && next[1].querySelector(".t.num");
      if (oldTime && nextTime) {
        const previous = oldTime.textContent;
        oldTime.textContent = nextTime.textContent;
        if (old.map(el => el.outerHTML).join("") === next.map(el => el.outerHTML).join("")) return;
        oldTime.textContent = previous;
      }
    }
    old.forEach(el => el.remove());
    if (html) {
      const empty = $(".empty", box);
      if (empty) empty.remove();
      box.insertAdjacentHTML("afterbegin", html);
      const link = at >= 0 && $$("[data-now] a", box)[at];
      if (link) link.focus({ preventScroll: true });
    } else if (!$(".ma-row, .empty", box)) box.insertAdjacentHTML("afterbegin", `<span class="empty">${emptyText}</span>`);
    capActivity(box);
  });
}
/* The banner art and the Games table's "Now" follow the header's presence too, as do the played dates. */
const liveGame = pres => pres && pres.status !== "offline" && pres.game_name ? pres : null;
function lastPlayedHtml(pres, id, last) {
  const g = liveGame(pres);
  // every unlisted game shares one id for other viewers, so it can't say which row is being played
  return g && !isUnlisted(id) && g.game_id === id ? `<span style="color:var(--online)">Now</span>` : lastPlayed(last);
}
/* The loaded dates go stale when a session watched on this page ends, so the server is asked for
   that game's again, and changed() redraws. at() gives the newer of that and the date passed in;
   both are the server's, as when this page saw the session end may be hours after it did. No
   presence (private or blocked) drops them, asks nothing and voids any answer on its way, and so
   does leaving the page (here). A game missing from the answer, or a failed request, changes
   nothing. */
function playedTracker(handle, pres, here, changed) {
  const dates = new Map();
  const idOf = p => { const g = liveGame(p); return g && g.game_id; };
  const at = (id, last) => {
    const got = dates.get(id);
    return got && !(Date.parse(last) >= Date.parse(got)) ? got : last;
  };
  let live = idOf(pres), lost = 0;
  const refresh = async id => {
    const n = lost;
    let games = [];
    try {
      // newest first, so the game just played is on the first page
      games = (await api("/users/" + encodeURIComponent(handle) + "/profile?show=games&sort=recent&limit=" + GPAGE + "&tz=" + encodeURIComponent(TZ), { keepSession: true })).games || [];
    } catch (e) { /* keep the date already shown */ }
    if (n !== lost || !here()) return;
    const g = games.find(x => x.game_id === id);
    if (!g || !g.last_played_at) return;
    dates.set(id, at(id, g.last_played_at));
    changed();
  };
  return {
    see(next) {
      const was = live;
      live = idOf(next);
      if (!next) { dates.clear(); lost++; }
      else if (!isUnlisted(was) && was !== live) refresh(was);
    },
    at,
  };
}
/* data-at keeps the server's date; only the text changes. */
function syncPlayedCells(root, pres, played) {
  const put = (el, html) => { if (el.innerHTML !== html) el.innerHTML = html; };
  $$("[data-gbody] [data-played]", root).forEach(td => put(td, lastPlayedHtml(pres, td.dataset.played, played.at(td.dataset.played, td.dataset.at))));
  // Most played: the Last played column, and the line under the name on phones
  $$("[data-last]", root).forEach(el => {
    const d = el.dataset, at = played.at(d.last, d.at);
    put(el, d.total == null ? tableValue(at ? lastPlayed(at) : "–") : mpSub({ total_min: +d.total, last_played_at: at }, d.week === "1"));
  });
}
/* The banner shows the listed game being played, else the main game. A game that leaves the
   header may have just been hidden, and so may the main game meanwhile, even if they are the same
   game, so every fallback from live art shows the default art until it has asked what is still
   listed.
   No presence at all (private or blocked, unlike offline) means the default art. */
function profileBanner(handle, pres, main) {
  let game = liveGame(pres), art = null, drawn = "", asked = 0, revoked = false;
  const url = () => {
    const g = game && !isUnlisted(game.game_id) ? game : main;
    return (g && gartUrl(g.game_id)) || "/assets/hero-fraglink.webp";
  };
  const draw = () => {
    const next = url();
    if (art && next !== drawn) art.style.backgroundImage = `url(${drawn = next})`;
  };
  const recheck = async () => {
    const n = ++asked;
    let games = [];
    try {
      games = (await api("/users/" + encodeURIComponent(handle) + "/profile?show=games&limit=" + GPAGE + "&tz=" + encodeURIComponent(TZ), { keepSession: true })).games || [];
    } catch (e) { /* can't tell, so show no game */ }
    if (n !== asked) return;
    main = games.find(g => g.listed !== false);
    draw();
  };
  return {
    url,
    attach(el) { art = el; drawn = url(); },
    show(next) {
      if (!next) {
        revoked = true;
        game = main = null;
        asked++; // an answer still on its way must not bring the art back
        return draw();
      }
      const was = game;
      game = liveGame(next);
      const left = was && !isUnlisted(was.game_id) && (!game || isUnlisted(game.game_id));
      if (left) main = undefined;
      // back in view: the main game was forgotten, so ask again
      if (revoked || left) recheck();
      revoked = false;
      draw();
    },
  };
}
/* Keeps that line, and onShow's copy of the presence, current while the profile is open; nothing
   else on the page is redrawn.
   What it shows always comes from /presence, which follows the profile's privacy rules (the
   friends list doesn't apply all of them). For a friend, the live friends socket says when to
   ask, with a slow check behind it; everyone else asks every 30 s while the tab is visible. */
const STATUS_TICK_MS = 30000, STATUS_FRIEND_MS = 300000, STATUS_HUNG_MS = 30000, STATUS_ICON_MS = 3000;
let statusWatchStop = null;
// the socket's hello and /friends order their keys differently
const presenceSig = p => JSON.stringify(p || null, (k, v) => v && typeof v === "object" ? Object.fromEntries(Object.entries(v).sort()) : v);
function watchProfileStatus(root, p, onShow) {
  if (statusWatchStop) statusWatchStop();
  const el = $(".pinfo .hero-status", root);
  if (!el || !p.presence) return;
  const owner = token(), friend = !!owner && p.relation === "friend";
  const path = "/users/" + encodeURIComponent(p.handle) + "/presence";
  let pres = p.presence, shown = heroStatus(pres).html, fetched = Date.now(), wait = 0;
  let seq = 0, busySince = 0, timer = 0, stopped = false, stale = false, friendSeen, unhear, unpush;
  const here = () => token() === owner && el.isConnected && location.pathname.toLowerCase().startsWith("/u/" + p.handle.toLowerCase());
  const pause = () => { clearTimeout(timer); timer = 0; };
  let width = innerWidth; // a new width wraps differently, so measure afresh
  const onResize = () => { if (innerWidth !== width) { width = innerWidth; el.style.minHeight = ""; } };
  addEventListener("resize", onResize);
  const stop = () => {
    stopped = true;
    pause();
    document.removeEventListener("visibilitychange", onVisible);
    removeEventListener("pagehide", pause);
    removeEventListener("pageshow", onVisible);
    removeEventListener("resize", onResize);
    if (unhear) unhear();
    if (unpush) unpush();
  };
  const draw = async () => {
    const n = seq, next = pres;
    // a slow icon must not hold the words back; a later redraw picks it up
    if (next) await Promise.race([loadIcons([next.game_id]), new Promise(done => setTimeout(done, STATUS_ICON_MS))]);
    if (stopped || n !== seq || next !== pres) return;
    if (onShow) onShow(next);
    const s = next ? heroStatus(next) : null;
    if (s && s.html === shown) return;
    // the line never gets shorter while the page is open, so nothing below it jumps up
    el.style.minHeight = el.offsetHeight + "px";
    el.style.visibility = s ? "" : "hidden";
    if (!s) { el.innerHTML = shown = ""; el.removeAttribute("title"); return; }
    const focused = el.contains(document.activeElement);
    el.className = s.cls; el.title = s.title; el.innerHTML = shown = s.html;
    syncPulse(el);
    const link = focused && $("a", el);
    if (link) link.focus({ preventScroll: true });
  };
  const check = async () => {
    if (stopped) return;
    if (!here()) return stop();
    // a change heard while hidden, backing off or mid-request is asked about afterwards
    if (document.visibilityState !== "visible" || (wait && Date.now() - fetched < wait) || (busySince && Date.now() - busySince < STATUS_HUNG_MS)) { stale = true; return; }
    stale = false;
    const n = ++seq;
    const asked = busySince = Date.now();
    schedule(); // the next one is due a tick after this one is sent, however long the answer takes
    try {
      const r = await api(path, { keepSession: true });
      if (stopped || n !== seq || !here()) return;
      pres = r.presence; fetched = asked; wait = 0;
      await draw();
    } catch (e) {
      if (stopped || n !== seq) return;
      if (e.status === 401 || e.status === 403 || e.status === 404) { pres = null; await draw(); stop(); }
      else if (e.status === 429) { fetched = Date.now(); wait = STATUS_FRIEND_MS; }
    } finally {
      if (n === seq) { busySince = 0; if (stale && !stopped && !wait && document.visibilityState === "visible") check(); }
    }
  };
  const schedule = () => {
    pause();
    if (stopped || document.visibilityState !== "visible") return;
    // the next tick never waits on this one's requests, which may not come back
    timer = setTimeout(() => {
      if (!here()) return stop();
      const hung = busySince && Date.now() - busySince >= STATUS_HUNG_MS;
      if (stale || hung || Date.now() - fetched >= (wait || (friend ? STATUS_FRIEND_MS : STATUS_TICK_MS)) - 1000) check();
      draw(); // the play time counts up in between
      schedule();
    }, STATUS_TICK_MS);
  };
  const onVisible = () => {
    if (stopped) return;
    if (document.visibilityState !== "visible") return pause();
    if (stale || Date.now() - fetched >= (wait || 5000)) check();
    schedule();
  };
  document.addEventListener("visibilitychange", onVisible);
  addEventListener("pagehide", pause);
  addEventListener("pageshow", onVisible);
  const heard = live => {
    if (stopped) return;
    const f = ((live.list && live.list.friends) || []).find(x => x.handle.toLowerCase() === p.handle.toLowerCase());
    const now = presenceSig(f && f.presence);
    // the first snapshot only matters if it already differs from what the page loaded with
    const changed = friendSeen === undefined
      ? !f || !f.presence || f.presence.status !== (pres && pres.status) || f.presence.game_id !== (pres && pres.game_id) || listenText(f.presence) !== listenText(pres)
      : now !== friendSeen;
    friendSeen = now;
    if (changed) check();
  };
  if (friend) {
    unhear = onFriendsLive(heard);
    unpush = onPresencePush(m => {
      if (!stopped && m && m.handle && String(m.handle).toLowerCase() === p.handle.toLowerCase()) check();
    });
    if (LIVE_FRIENDS.list) heard(LIVE_FRIENDS); // the socket answered before the profile did
  }
  schedule();
  statusWatchStop = stop;
}
function genreParts(s) {
  return String(s || "").split(/\s*[,·]\s*/).map(x => shortGenre(x)).filter(Boolean);
}
function genreMatches(genre, selected) {
  if (!selected) return true;
  const want = String(selected).toLowerCase();
  return genreParts(genre).some(g => g.toLowerCase() === want) || String(genre || "").toLowerCase() === want;
}
function dayStamp(d) {
  const today = (d && (d.date || d.day)) || "";
  const now = new Date();
  const key = now.getFullYear() + "-" + String(now.getMonth() + 1).padStart(2, "0") + "-" + String(now.getDate()).padStart(2, "0");
  return today === key || String(d && d.dow || "").toUpperCase() === ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"][now.getDay()];
}
function qs(name) { return new URLSearchParams(location.search).get(name); }
// Browsers drop tabs and newlines from URLs, so "/\t/host" would leave the site.
function safeNext(n) { return n && n.startsWith("/") && !n.startsWith("//") && !n.includes("\\") && !/[\u0000-\u001f\u007f]/.test(n) ? n : null; }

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
  if (src) return `<img class="${cls || ""}" src="${esc(src)}" alt="" loading="eager" width="20" height="20" data-icon-fallback="${esc(name || "?")}">`;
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
  return href ? `<a class="glink" href="${href}"${tip}>${body}</a>` : (name && inner == null ? `<span class="glink"${tip}>${body}</span>` : body);
}
function gameMetaHtml(g) {
  const rows = [["Genre", g && genreLabel(g.genre || g.genres)], ["Developer", g && g.developer], ["Released", g && releaseYear(g.release_date)]].filter(([, v]) => v && String(v).trim() && v !== "—");
  return `<dl class="gmeta" id="ap-meta"${rows.length ? "" : " hidden"}>${rows.map(([k, v]) => `<div><dt>${k}</dt><dd>${esc(String(v).trim())}</dd></div>`).join("")}</dl>`;
}
/* A friend's current game: 20px icon (letter when there is none) and name, one link to the game
   page. Unlisted games, and names the server withholds, stay as the plain text it sent. */
function friendGameHtml(id, name) {
  const href = String(id || "").startsWith("manual:") ? "" : gameHref(id, name);
  if (!href) return esc(name || "");
  return `<a class="glink fgame" href="${href}" title="${esc(name || "")}">${icon(id, name)}<span>${esc(name || "")}</span></a>`;
}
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
        g.fillStyle = "#1b1d22"; g.fillRect(0, 0, n, n);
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
  const state = st === "playing" || st === "online" ? "online" : st === "away" ? "away" : "offline";
  return `<div class="fa ${cls} fp-avatar">${pic}<span class="dot fp-dot fp-corner ${state}${st === "playing" ? " now" : ""}" title="${esc(stLabel)}" style="--fx-at:${-(Date.now() % 2000)}ms"></span></div>`;
}
const artUrl = appid => appid ? `/api/v1/art/${encodeURIComponent(appid)}.jpg` : null;
/* Banner art by game id (server picks Steam / Discord directory / admin upload). */
const gartUrl = id => id && !isUnlisted(id) ? `/api/v1/game-art/${encodeURIComponent(id)}.jpg` : null;
function artHue(s) { let h = 0; for (const c of String(s || "")) h = (h * 31 + c.charCodeAt(0)) >>> 0; return h % 6; }
const ART_GRAD = ["#2a2d33,#15171b", "#3a342c,#181614", "#2c3330,#141816", "#3a2e24,#181410", "#3a2a2c,#181416", "#2e3034,#15171b"];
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
const plural = (n, w) => nf.format(n) + " " + w + (n === 1 ? "" : "s");
function hrsShort(min) { min = min || 0; if (min <= 0) return "0"; if (min < 60) return "<1"; return nf.format(Math.round(min / 60)); }

/* The retro look on wider screens, the live one on phones. */
const retroOnWide = html => `<div class="retro">${html}</div>`;

/* ---------- header / footer ---------- */
const mobileNavMq = () => matchMedia("(max-width: 768px)");
function navItems(u) {
  return u
    ? [["home", "/", "Home"], ["profile", "/u/" + encodeURIComponent(u.handle), "Profile"], ["games", "/games", "Games"], ["download", "/download", "Download"]]
    : [["home", "/", "Home"], ["games", "/games", "Games"], ["download", "/download", "Download"], ["faq", "/faq", "FAQ"]];
}
function navActive(k, page) {
  return k === "home" ? page === "home"
    : k === "profile" ? page === "profile"
    : k === "games" ? (page === "games" || page === "game")
    : k === "download" ? page === "download"
    : k === "faq" ? page === "faq" : false;
}
function setNavInert() {
  const nav = $(".nav"), right = $(".top .right"), drawer = $("#site-drawer");
  const mobile = mobileNavMq().matches, open = document.body.classList.contains("nav-open");
  [nav, right].forEach(el => {
    if (!el) return;
    if (mobile) { el.setAttribute("inert", ""); el.setAttribute("aria-hidden", "true"); }
    else { el.removeAttribute("inert"); el.removeAttribute("aria-hidden"); }
  });
  if (drawer) {
    if (!mobile || !open) { drawer.setAttribute("inert", ""); drawer.setAttribute("aria-hidden", "true"); }
    else { drawer.removeAttribute("inert"); drawer.setAttribute("aria-hidden", "false"); }
  }
}
function closeNavDrawer(restore) {
  const tog = $(".nav-toggle"), drawer = $("#site-drawer"), back = $("#nav-backdrop");
  document.body.classList.remove("nav-open");
  document.documentElement.classList.remove("nav-lock");
  if (tog) tog.setAttribute("aria-expanded", "false");
  if (drawer) drawer.hidden = true;
  if (back) back.hidden = true;
  setNavInert();
  if (restore && tog) tog.focus();
}
function openNavDrawer() {
  const tog = $(".nav-toggle"), drawer = $("#site-drawer"), back = $("#nav-backdrop"), closeBtn = $(".nav-close");
  if (!drawer) return;
  drawer.hidden = false;
  if (back) back.hidden = false;
  document.body.classList.add("nav-open");
  document.documentElement.classList.add("nav-lock");
  if (tog) tog.setAttribute("aria-expanded", "true");
  setNavInert();
  // the drawer grows out of the Menu button (its own box is still scaled, so measure the layout)
  if (tog) {
    const b = tog.getBoundingClientRect();
    drawer.style.setProperty("--fx-origin", `${Math.round(b.left + b.width / 2 - (document.documentElement.clientWidth - drawer.offsetWidth))}px ${Math.round(b.top + b.height / 2)}px`);
  }
  if (closeBtn) closeBtn.focus();
}
function fillDrawer() {
  const body = $("#site-drawer-body");
  if (!body) return;
  const u = me(), page = document.body.dataset.page;
  const items = u
    ? [["/", "Home", navActive("home", page)], ["/u/" + encodeURIComponent(u.handle), "Profile", navActive("profile", page)], ["/games", "Games", navActive("games", page)], ["/download", "Download", navActive("download", page)], ["/settings", "Settings", page === "settings"]]
    : [["/", "Home", navActive("home", page)], ["/games", "Games", navActive("games", page)], ["/download", "Download", navActive("download", page)], ["/faq", "FAQ", navActive("faq", page)]];
  const links = items.map(([href, label, on]) => `<a href="${href}" class="nav-drawer-a${on ? " on" : ""}">${label}</a>`).join("");
  if (u) {
    body.innerHTML = `<div class="nav-drawer-user">${u.avatar && u.avatar.kind && u.avatar.kind !== "default" ? avatar(u.avatar, 44, "mini-av") : `<span class="pav">${esc((u.display_name || u.handle || "?").slice(0, 1).toUpperCase())}</span>`}<div><b>${esc(u.display_name || u.handle)}</b><span>@${esc(u.handle)}</span></div></div>
      <form class="find nav-drawer-find" role="search"><input class="search" type="search" name="q" placeholder="Find a player" aria-label="Find a player" autocomplete="off"></form>
      <nav class="nav-drawer-nav" aria-label="Account">${links}</nav>
      <button type="button" class="nav-drawer-a nav-drawer-out" data-logout>Sign out</button>`;
    const find = $(".find", body);
    if (find) find.addEventListener("submit", e => {
      e.preventDefault(); const q = e.target.q.value.trim().replace(/^@/, "");
      if (q) location.href = "/u/" + encodeURIComponent(q);
    });
    const out = $("[data-logout]", body);
    if (out) out.addEventListener("click", logout);
  } else {
    body.innerHTML = `<nav class="nav-drawer-nav" aria-label="Site">${links}</nav>
      <a class="btn nav-drawer-signin" href="/login${page === "login" ? "" : "?next=" + encodeURIComponent(location.pathname)}">Sign in</a>
      <a class="btn pri nav-drawer-get" href="/download">Get Fraglink</a>`;
  }
}
function wireDrawer() {
  const tog = $(".nav-toggle"), drawer = $("#site-drawer"), back = $("#nav-backdrop"), closeBtn = $(".nav-close");
  if (!tog || tog._wired) return;
  tog._wired = 1;
  tog.addEventListener("click", () => { if (document.body.classList.contains("nav-open")) closeNavDrawer(true); else openNavDrawer(); });
  if (closeBtn) closeBtn.addEventListener("click", () => closeNavDrawer(true));
  if (back) back.addEventListener("click", () => closeNavDrawer(true));
  if (drawer) drawer.addEventListener("click", e => { if (e.target.closest("a")) closeNavDrawer(false); });
  document.addEventListener("keydown", e => { if (e.key === "Escape" && document.body.classList.contains("nav-open")) { e.preventDefault(); closeNavDrawer(true); } });
  const sync = () => {
    if (!mobileNavMq().matches) closeNavDrawer(false);
    else setNavInert();
  };
  mobileNavMq().addEventListener("change", sync);
  sync();
}
function renderHeader() {
  const u = me(), page = document.body.dataset.page;
  const nav = $(".nav");
  if (nav) {
    nav.innerHTML = navItems(u).map(([k, href, label]) => {
      const active = navActive(k, page);
      return `<a href="${href}" class="${active ? "on" : ""}">${active ? "<i></i>" : ""}${label}</a>`;
    }).join("");
  }
  wireDrawer();
  fillDrawer();
  renderRetroNav(u, page);
  $$(".top .right").forEach(right => fillHeaderRight(right, u, page));
  setNavInert();
}
/* retro:start */
/* The wide-screen (retro) header's own links, with the friend request badge. */
function renderRetroNav(u, page) {
  const nav = $("#rtop .nav");
  if (!nav) return;
  const items = [["home", "/", "Home"]];
  if (u) {
    items.push(["profile", "/u/" + encodeURIComponent(u.handle), "Profile"], ["friends", "/friends", "Friends"], ["games", "/games", "Games"]);
    items.push(["download", "/download", "Download"], ["faq", "/faq", "FAQ"]);
  } else {
    items.push(["download", "/download", "Download"], ["faq", "/faq", "FAQ"], ["games", "/games", "Games"]);
  }
  const mine = page === "profile" && u && String(location.pathname.split("/")[2]).toLowerCase() === u.handle.toLowerCase();
  nav.innerHTML = items.map(([k, href, label]) => {
    const on = ((k === page || (k === "games" && page === "game")) && (k !== "profile" || mine)) ? "on" : "";
    const badge = (k === "friends" && LIVE_FRIENDS.incoming > 0)
      ? `<span class="nav-badge" title="${LIVE_FRIENDS.incoming} friend request${LIVE_FRIENDS.incoming === 1 ? "" : "s"}">${LIVE_FRIENDS.incoming > 99 ? "99+" : LIVE_FRIENDS.incoming}</span>`
      : "";
    return `<a href="${href}" class="${on}">${label}${badge}</a>`;
  }).join("");
}
/* retro:end */
/* A click outside closes the account menu. One listener, however often the header is redrawn. */
document.addEventListener("click", () => $$(".who-menu.open").forEach(m => m.classList.remove("open")));
function fillHeaderRight(right, u, page) {
  if (u) {
    right.innerHTML = `<form class="find" role="search"><input class="search" type="search" name="q" placeholder="Find a player" aria-label="Find a player" autocomplete="off"></form>
      <div class="who-menu umenu"><button type="button" class="userpill" aria-haspopup="true">${u.avatar && u.avatar.kind && u.avatar.kind !== "default" ? avatar(u.avatar, 28, "mini-av") : `<span class="pav">${esc((u.display_name || u.handle || "?").slice(0, 1).toUpperCase())}</span>`}<span title="@${esc(u.handle)}">${esc(u.display_name || u.handle)}</span><span class="caret">▾</span></button>
      <div class="menu" role="menu"><a href="/u/${encodeURIComponent(u.handle)}">Profile</a><a href="/friends">Friends</a><a href="/settings">Settings</a><a href="/faq">FAQ</a>${u.staff_role ? '<a href="/admin">Admin</a>' : ""}<hr><button type="button" data-logout>Log out</button></div></div>`;
    const wm = $(".who-menu", right);
    $("button", wm).addEventListener("click", e => { e.stopPropagation(); if (wm.classList.toggle("open")) growFrom($(".menu", wm), e.currentTarget); });
    $("[data-logout]", right).addEventListener("click", logout);
    $(".find", right).addEventListener("submit", e => {
      e.preventDefault(); const q = e.target.q.value.trim().replace(/^@/, "");
      if (q) location.href = "/u/" + encodeURIComponent(q);
    });
  } else {
    right.innerHTML = `<a class="btn" href="/login${page === "login" ? "" : "?next=" + encodeURIComponent(location.pathname)}">Sign in</a><a class="btn pri" href="/download">Get Fraglink</a>`;
  }
}
async function logout() {
  try { await api("/auth/logout", { method: "POST", keepSession: true }); }
  catch (e) {
    // only the server can drop the cookie, so don't look signed out while it still works
    if (e.status !== 401) { alert(e.message); return; }
  }
  clearSession(); location.href = "/";
}
function requireLogin() {
  if (token()) return true;
  location.replace("/login?next=" + encodeURIComponent(location.pathname + location.search));
  return false;
}
function showErr(el, e) { el.className = "alert err"; el.textContent = e.message || String(e); el.hidden = false; }
function showOk(el, msg) { el.className = "alert ok"; el.textContent = msg; el.hidden = false; }

/* ---------- motion (motion.css) ---------- */
const motionOk = () => !matchMedia("(prefers-reduced-motion: reduce)").matches;
/* A failed form: the usual text error, with a short shake that dies away. */
function formErr(el, e) {
  showErr(el, e);
  el.classList.remove("fx-shake");
  void el.offsetWidth; // restart it for a second error in a row
  el.classList.add("fx-shake");
}
function announceSave(text) {
  let live = document.getElementById("save-announcer");
  if (!live) {
    live = document.createElement("div");
    live.id = "save-announcer";
    live.className = "save-sr";
    live.setAttribute("aria-live", "polite");
    live.setAttribute("aria-atomic", "true");
    document.body.appendChild(live);
  }
  live.textContent = "";
  setTimeout(() => { live.textContent = text; }, 30);
}
function showSaveNote(el, text) {
  const m = el && $("[data-msg]", el);
  if (m) { m.className = "save-note"; m.textContent = text; m.hidden = false; }
}
function saveButton(btn) {
  if (btn._saveState) btn._saveState.reset();
  const original = Array.from(btn.childNodes);
  const width = btn.getBoundingClientRect().width;
  const oldWidth = btn.style.width;
  const wasFocused = document.activeElement === btn;
  const originalWrap = document.createElement("span");
  originalWrap.className = "save-original";
  original.forEach(n => originalWrap.appendChild(n));
  const status = document.createElement("span");
  status.className = "save-state";
  status.setAttribute("aria-hidden", "true");
  status.innerHTML = '<i class="save-spinner"></i>';
  btn.replaceChildren(originalWrap, status);
  btn.style.width = width + "px";
  btn.classList.add("save-active", "save-busy");
  btn.disabled = true;
  btn.setAttribute("aria-busy", "true");
  let timer = null, done = false;
  const state = {
    busy: true,
    reset() {
      if (done) return;
      done = true;
      clearTimeout(timer);
      btn.replaceChildren(...original);
      btn.style.width = oldWidth;
      btn.classList.remove("save-active", "save-busy", "save-success", "fx-shake");
      btn.removeAttribute("aria-busy");
      if (btn._saveState === state) delete btn._saveState;
    },
    success() {
      state.busy = false;
      btn.disabled = false;
      btn.removeAttribute("aria-busy");
      btn.classList.remove("save-busy");
      btn.classList.add("save-success");
      status.innerHTML = '<i class="fx-tick"></i><span>Saved</span>';
      // Measure the status content itself; flex children can shrink without increasing scrollWidth.
      const label = status.querySelector("span");
      const range = document.createRange();
      range.selectNodeContents(label);
      const needed = 14 + 7 + range.getBoundingClientRect().width;
      if (needed > btn.clientWidth - 4) {
        status.classList.add("save-compact");
      }
      if (wasFocused && btn.isConnected) btn.focus({ preventScroll: true });
      announceSave("Saved");
      timer = setTimeout(state.reset, 1500);
    },
    error() {
      state.busy = false;
      btn.disabled = false;
      state.reset();
      if (wasFocused && btn.isConnected) btn.focus({ preventScroll: true });
      btn.classList.remove("fx-shake");
      if (motionOk()) {
        void btn.offsetWidth;
        btn.classList.add("fx-shake");
        btn.addEventListener("animationend", () => btn.classList.remove("fx-shake"), { once: true });
      }
    },
    cancel() {
      state.busy = false;
      btn.disabled = false;
      state.reset();
    }
  };
  btn._saveState = state;
  return state;
}
/* A successful save: the usual message, with a tick that draws itself. */
function showSaved(el, msg) {
  showOk(el, msg);
  const tick = document.createElement("i");
  tick.className = "fx-tick";
  tick.setAttribute("aria-hidden", "true");
  el.prepend(tick);
}
/* Opening animations run once per page view, including reloads and returning to a page.
   Live refreshes of the same page never start them again. */
const introSeen = new Set();
function firstLook(key) {
  if (introSeen.has(key)) return false;
  introSeen.add(key);
  return true;
}
/* Digits slide up one by one, over about 800 ms. Screen readers get the final value all along. */
function popIn(el) {
  if (!motionOk() || !el.isConnected) return null;
  const text = el.firstChild;
  if (!text || text.nodeType !== 3 || !/\d/.test(text.nodeValue)) return null;
  const chars = Array.from(text.nodeValue), step = Math.min(100, 440 / Math.max(1, chars.length - 1));
  const box = document.createElement("fx-num");
  box.classList.add("fx-wait");
  box.innerHTML = `<fx-sr>${esc(text.nodeValue)}</fx-sr><fx-digits aria-hidden="true">${chars.map((c, i) => `<fx-d style="animation-delay:${Math.round(i * step)}ms">${esc(c)}</fx-d>`).join("")}</fx-digits>`;
  el.replaceChild(box, text);
  const cancel = () => { if (box.parentNode === el) el.replaceChild(text, box); };
  return {
    cancel,
    start() {
      if (box.parentNode !== el) return;
      box.classList.remove("fx-wait");
      setTimeout(cancel, 840);
    }
  };
}
/* Wait until each chart or number is on screen. Groups are the containers from the first draw,
   so content that a live refresh replaces later appears without animating. */
const introPending = new Set();
let introMutations = null;
function pruneIntros() {
  introPending.forEach(stop => stop.prune());
}
function intro(root, key, totals) {
  if (!root || !motionOk() || !firstLook(key)) return;
  if (!("IntersectionObserver" in window)) return;
  const items = new Map();
  if (totals) $$(totals, root).forEach(el => {
    const digits = popIn(el);
    if (digits) items.set(el, digits);
  });
  const groups = new Set();
  $$(".bars .b,.hb i,.msbar i", root).forEach(bar => {
    let group = bar.closest(".bars,table,.mss,.msbar,.nextms,.mpr,.card,section") || bar.parentElement;
    // Observe an unscaled container above the bars themselves.
    if (group.matches(".bars,.mpr")) group = group.parentElement || group;
    groups.add(group);
  });
  const addBars = (el, delay = null) => {
    el.classList.add("fx-wait");
    items.set(el, {
      cancel: () => el.classList.remove("fx-wait"),
      start: () => {
        if (delay !== null) $$(".hb i", el).forEach(bar => bar.style.setProperty("--fx-delay", delay + "ms"));
        el.classList.remove("fx-wait");
        el.classList.add("fx-grow");
        setTimeout(() => el.classList.remove("fx-grow"), 700 + (delay === null ? 720 : delay) + 100);
      }
    });
  };
  // A big table can extend beyond the screen; observe its rows separately for phones.
  groups.forEach(group => {
    if (group.matches("table")) {
      const rows = Array.from(group.querySelectorAll("tbody tr")).filter(row => row.querySelector(".hb i"));
      rows.forEach((row, i) => addBars(row, Math.min(i, 12) * 60));
    } else addBars(group);
  });
  if (!items.size) return;
  let observer;
  const drop = el => {
    observer.unobserve(el);
    items.delete(el);
  };
  const stop = () => {
    observer.disconnect();
    items.forEach(item => item.cancel());
    items.clear();
    introPending.delete(stop);
    if (!introPending.size && introMutations) {
      introMutations.disconnect();
      introMutations = null;
    }
  };
  try {
    observer = new IntersectionObserver(entries => {
      entries.forEach(entry => {
        const el = entry.target, item = items.get(el);
        if (!item) return;
        if (!el.isConnected) {
          drop(el);
          item.cancel();
        } else if (entry.isIntersecting && (entry.intersectionRatio >= 0.3 ||
            (entry.rootBounds && entry.boundingClientRect.height > entry.rootBounds.height &&
             entry.intersectionRect.height >= entry.rootBounds.height * 0.3))) {
          drop(el);
          if (motionOk()) item.start(); else item.cancel();
        }
      });
      if (!items.size) stop();
    }, { threshold: [0, 0.1, 0.2, 0.3] });
  } catch (e) {
    items.forEach(item => item.cancel());
    return;
  }
  stop.prune = () => {
    items.forEach((item, el) => {
      if (!el.isConnected) {
        drop(el);
        item.cancel();
      }
    });
    if (!items.size) stop();
  };
  introPending.add(stop);
  items.forEach((item, el) => observer.observe(el));
  if (!introMutations && "MutationObserver" in window) {
    introMutations = new MutationObserver(records => {
      if (records.some(record => record.removedNodes.length)) pruneIntros();
    });
    introMutations.observe(document.body || document.documentElement, { childList: true, subtree: true });
  }
  stop.prune();
}
const reducedIntro = matchMedia("(prefers-reduced-motion: reduce)");
if (reducedIntro.addEventListener) reducedIntro.addEventListener("change", e => {
  if (e.matches) Array.from(introPending).forEach(stop => stop());
});
window.addEventListener("pagehide", () => {
  Array.from(introPending).forEach(stop => stop());
});
window.addEventListener("pageshow", e => {
  if (!e.persisted) return;
  Array.from(introPending).forEach(stop => stop());
  introSeen.clear();
  introReplays.forEach(run => run());
});
const introReplays = [];
function startIntro(root, key, totals) {
  introReplays.push(() => { if (root && root.isConnected) intro(root, key, totals); });
  intro(root, key, totals);
}
/* Keep the playing dot's 2 s pulse in step with the clock, so a redraw doesn't restart it. */
function syncPulse(root) {
  $$(".dot.now,.sdot.now", root).forEach(d => d.style.setProperty("--fx-at", -(Date.now() % 2000) + "ms"));
}
/* A pop-up grows out of the button that opened it. */
function growFrom(pop, btn) {
  pop.style.animation = "none"; // measure it at full size
  const p = pop.getBoundingClientRect(), b = btn.getBoundingClientRect();
  pop.style.transformOrigin = `${Math.round(b.left + b.width / 2 - p.left)}px ${Math.round(b.top + b.height / 2 - p.top)}px`;
  pop.style.animation = "";
}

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
async function installerSize() {
  try {
    const r = await fetch(STABLE_DOWNLOAD, { method: "HEAD", cache: "no-store" });
    const n = Number(r.headers.get("content-length") || 0);
    if (n > 0) return (n / (1024 * 1024)).toFixed(1) + " MB";
  } catch (e) {}
  return "";
}
function fmtBytesMb(n) { return n > 0 ? (n / (1024 * 1024)).toFixed(1) + " MB" : ""; }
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
    let dateSrc = l.date || "";
    try {
      const cd = await changelog();
      const hit = (cd.entries || []).find(e => e.area === "App" && (e.version === l.version || e.version === l.raw));
      if (hit && hit.date) dateSrc = hit.date;
    } catch (e) {}
    const date = dateSrc ? shortDay(dateSrc) : "";
    vers.forEach(v => { v.textContent = "Version " + l.version + (date ? " · " + date : "") + " · Windows 10/11, 64-bit"; });
    $$("[data-rel-ver],[data-dl-ver]").forEach(el => { el.textContent = "v" + l.version; });
    $$("[data-rel-date]").forEach(el => { el.textContent = date || "—"; });
    $$("[data-dl-date]").forEach(el => { el.textContent = date ? "Released " + date : ""; });
    const size = await installerSize();
    const file = "fraglink-setup.exe" + (size ? " · " + size : "");
    $$("[data-dl-file]").forEach(el => { el.textContent = file; });
    $$("[data-rel-full]").forEach(el => { el.textContent = l.version + (date ? " · Released " + date : ""); });
    $$("[data-dl-bottom]").forEach(b => { b.textContent = "Download v" + l.version; });
  } catch (e) {
    vers.forEach(v => { v.textContent = "Download's not available right now. Try again in a few minutes."; });
    $$("[data-rel-full],[data-dl-date]").forEach(el => { el.textContent = "Release details are unavailable right now."; });
  }
}

/* ---------- live friends (WebSocket signed in by the cookie, 20s poll fallback) ---------- */
const LIVE_FRIENDS = { incoming: 0, friends: 0, online: 0, list: null, _ws: null, _poll: null, _onChange: [], _onPush: [] };
// returns the remover; it swaps in a new array, so removing during a notify skips nobody
function onFriendsLive(fn) {
  LIVE_FRIENDS._onChange.push(fn);
  return () => { LIVE_FRIENDS._onChange = LIVE_FRIENDS._onChange.filter(f => f !== fn); };
}
function onPresencePush(fn) {
  LIVE_FRIENDS._onPush.push(fn);
  return () => { LIVE_FRIENDS._onPush = LIVE_FRIENDS._onPush.filter(f => f !== fn); };
}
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
  if (!token()) return null;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return proto + "//" + location.host + "/api/v1/ws";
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
          if (m.type === "presence") {
            LIVE_FRIENDS._onPush.forEach(fn => { try { fn(m); } catch (e) { console.error(e); } });
          }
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
/* Entries come from the API only, and only hold what players notice. A heading with
   nothing under it is left out. */
const CL_PARTS = [["Features", "new"], ["Improvements", "changes"], ["Fixes", "fixes"]];
/* The monthly history entries (October, November and December 2026) show as "December 2026". */
const CL_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const CL_MONTH_ENTRIES = new Set(["2026-10-31", "2026-11-30", "2026-12-30"]);
function clMonth(e) {
  const m = /^(\d{4})-(\d{2})-\d{2}$/.exec(e.date || "");
  return m && CL_MONTH_ENTRIES.has(e.date) ? CL_MONTHS[+m[2] - 1] + " " + m[1] : e.label;
}
function clSection(e) {
  const list = (h, items, html) => items && items.length && html !== "" ? `<h4 class="cl-h cl-${h.toLowerCase()}"><span>${h}</span></h4><div class="md-content">${typeof html === "string" ? html : `<ul>${items.map(i => `<li>${esc(i)}</li>`).join("")}</ul>`}</div>` : "";
  const sec = document.createElement("section");
  sec.className = "panel"; sec.dataset.k = e.area; sec.dataset.date = e.date;
  sec.innerHTML = `<h2>${htab(`${esc(clMonth(e))}`)}</h2><div class="body">${e.version ? `<h3>${esc(e.version)}</h3>` : ""}${list("Features", e.new, e.new_html)}${list("Improvements", e.changes, e.changes_html)}${list("Fixes", e.fixes, e.fixes_html)}</div>`;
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
  const PER = 8;
  let p = 1;
  const render = () => {
    const secs = $$(".changelog section[data-k]");
    secs.forEach(s => { s.hidden = true; });
    const shown = secs;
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
  render();
};

/* ---------- /connect/wow: upload FraglinkPlayed.lua by hand, same checks as the app ---------- */
pages.wowupload = async () => {
  const el = $("#wu");
  if (!token()) {
    const shell = $("#wu-shell") || el;
    shell.innerHTML = `<section class="panel"><h2><span class="tab">Sign in to connect World of Warcraft</span></h2><div class="body"><p>Sign in to upload /played hours and connect your characters.</p><p><a class="btn pri" href="/login?next=${encodeURIComponent(location.pathname + location.search)}">Sign in</a> <a class="btn" href="/signup">Create an account</a></p></div></section>`;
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
    color: c => ({ MAGE: "#69CCF0", HUNTER: "#ABD473", WARRIOR: "#C79C6E", ROGUE: "#FFF569", PRIEST: "#FFFFFF", PALADIN: "#F58CBA", DRUID: "#FF7D0A", WARLOCK: "#9482C9", SHAMAN: "#0070DE", MONK: "#00FF96", DEATHKNIGHT: "#D54560", DEMONHUNTER: "#A330C9", EVOKER: "#33937F" }[key(c)] || "#9A9CA0"),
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

/* ---------- Home (Option D) ----------
   Past 7 days = the rolling 7 local days from /home and /home/week. Labels use that
   window and its date range everywhere the same figures appear. */
const h1 = t => (Math.max(0, t || 0) / 10).toFixed(1) + " h";
const hm = s => { s = Math.max(0, Math.round(s || 0)); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60); return h ? `${h}h${m ? " " + String(m).padStart(2, "0") + "m" : ""}` : `${Math.max(1, m)}m`; };
const tenthsH = t => (Math.max(0, t || 0) / 10).toFixed(1);
const DOW = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
function barsHtml(days, maxH) {
  const mx = Math.max(0.1, ...(days || []).map(d => (d.tenths || 0) / 10));
  const empty = !(days || []).some(d => (d.tenths || 0) > 0);
  return (days || []).map(d => {
    const v = (d.tenths || 0) / 10;
    const h = Math.max(2, Math.round(v / mx * (maxH || 70)));
    return `<div class="d${v && v === mx ? " peak" : ""}${v ? "" : " zero"}"><span class="v">${empty ? "" : (v ? v.toFixed(1) : "0")}</span><i class="b" style="height:${h}px"></i></div>`;
  }).join("");
}
function sessionAvatar(profile, user) {
  if (profile && user && profile.handle && user.handle && profile.handle.toLowerCase() === user.handle.toLowerCase() && profile.avatar) return profile.avatar;
  return (user && user.avatar) || { kind: "default", color: 0 };
}
function linkedLabel(l) {
  const d = String((l && l.display) || "").trim();
  if (!d || (l && l.provider === "spotify" && /^\d+$/.test(d))) return "Linked";
  return d;
}
const CONN_TINT = { steam: "#C7D5E0", bnet: "#38A9FF", discord: "#8895FF", spotify: "#1ED760" };
function connVerified(l) { return !!(l && l.verified && l.provider !== "spotify"); }
function connIconsHtml(linked) {
  const items = (linked || []).filter(l => BRAND[l.provider]);
  if (!items.length) return "";
  return `<div class="conn-icons" data-conn-icons>${items.map((l, i) => {
    const [nm, , path] = BRAND[l.provider];
    const verified = connVerified(l);
    const who = String(l.display || "").trim();
    const label = `${nm} account${who ? ", " + who : ""}, ${verified ? "verified" : "linked"}`;
    const popId = `conn-pop-${esc(l.provider)}-${i}`;
    return `<div class="conn-ico-wrap"><button type="button" class="conn-ico" data-conn="${esc(l.provider)}" aria-expanded="false" aria-controls="${popId}" aria-label="${esc(label)}" style="--pc:${CONN_TINT[l.provider] || "#C7D5E0"}"><svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="${path}"/></svg></button>
      <div class="conn-pop" id="${popId}" role="dialog" aria-label="${esc(nm)}" hidden>
        <div class="conn-pop-h"><b>${esc(nm)}</b>${verified ? `<span class="conn-ok">✓ Verified</span>` : `<span class="conn-linked">Linked</span>`}</div>
        ${who && !(l.provider === "spotify" && /^\d+$/.test(who)) ? `<div class="conn-pop-name">${esc(who)}</div>` : ""}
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
  const tapUi = () => mobileNavMq().matches || !fine.matches;
  let hideT = 0;
  const open = btn => {
    clearTimeout(hideT);
    closeConnPops(btn);
    const pop = document.getElementById(btn.getAttribute("aria-controls"));
    if (!pop) return;
    btn.setAttribute("aria-expanded", "true");
    const opening = pop.hidden;
    if (opening) pop.style.animation = "none"; // it's measured to place it
    placeConnPop(btn, pop);
    if (opening) growFrom(pop, btn);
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
/* Uploaded PNGs have a much smaller WebP copy at <url>.webp. If that doesn't load (an older
   server, or no WebP support) the error handler puts the original back. */
function newsSrc(src) {
  return /^(https:\/\/playfraglink\.com)?\/api\/v1\/news-img\/[a-z0-9]+\.png$/.test(src || "")
    ? `src="${esc(src)}.webp" data-orig="${esc(src)}"` : `src="${esc(src)}"`;
}
function newsThumb(src) {
  return src ? `<img ${newsSrc(src)} alt="" loading="lazy" data-news-fallback>` : `<span class="news-fallback" aria-hidden="true"></span>`;
}
function changelogHeadline(e) {
  if (e && e.area === "App" && e.version) return "Fraglink " + e.version;
  if (e && e.version) return String(e.version);
  return ((e && e.area) || "Site") + " update";
}
function weekDays(profile) {
  const days = profile && profile.overall && profile.overall.days;
  if (Array.isArray(days) && days.length) return days.map(d => ({ ...d, dow: String(d.dow || "").toUpperCase() }));
  return daysFromRecent(profile && profile.recent);
}
function daysFromRecent(recent) {
  const today = dayKey(Date.now());
  const keys = [];
  for (let i = 6; i >= 0; i--) {
    const d = new Date(Date.now() - i * 86400000);
    keys.push(dayKey(d));
  }
  const secs = Object.fromEntries(keys.map(k => [k, 0]));
  (recent || []).forEach(r => { const k = dayKey(r.ended_at); if (k in secs) secs[k] += r.duration_s || 0; });
  return keys.map(k => ({ date: k, tenths: Math.round(secs[k] / 360), dow: DOW[new Date(k + "T12:00:00Z").getUTCDay()] }));
}
function weekHours(g) {
  if (!g) return "–";
  if (g.tenths_7d) return h1(g.tenths_7d);
  if (g.tenths) return h1(g.tenths);
  if (g.minutes_7d) return (g.minutes_7d / 60).toFixed(1) + " h";
  if (g.minutes) return (g.minutes / 60).toFixed(1) + " h";
  return "–";
}
const GENRE_SHORT = {
  "massively multiplayer online role-playing game": "MMO",
  "massively multiplayer online role playing game": "MMO",
  "massively multiplayer online game": "MMO",
  "mmorpg": "MMO",
  "mmo": "MMO",
  "first-person shooter": "FPS",
  "first person shooter": "FPS",
  "fps": "FPS",
  "role-playing game": "RPG",
  "role playing game": "RPG",
  "rpg": "RPG",
  "real-time strategy": "RTS",
  "real time strategy": "RTS",
  "rts": "RTS",
  "action-adventure game": "Action",
  "action adventure game": "Action",
  "action-adventure": "Action",
  "action game": "Action",
  "survival game": "Survival",
  "sandbox game": "Sandbox",
  "simulation game": "Simulation",
  "space flight simulation game": "Simulation",
  "construction and management simulation": "Simulation",
  "retro-style video game": "Retro",
  "science fiction video game": "Sci-fi",
  "indie game": "Indie",
  "strategy game": "Strategy",
  "adventure game": "Adventure",
  "racing game": "Racing",
  "sports game": "Sports"
};
function shortGenre(part) {
  const raw = String(part || "").trim();
  if (!raw) return "";
  const key = raw.toLowerCase();
  if (GENRE_SHORT[key]) return GENRE_SHORT[key];
  return raw.replace(/\s+(video )?game$/i, "").replace(/-/g, " ");
}
function genreLabel(s) {
  const seen = new Set();
  const parts = [];
  String(s || "").split(/\s*[,·]\s*/).map(x => x.trim()).filter(Boolean).forEach(part => {
    const short = shortGenre(part);
    const k = short.toLowerCase();
    if (!short || seen.has(k)) return;
    seen.add(k);
    parts.push(short);
  });
  return parts.length ? parts.slice(0, 2).join(" · ") : "—";
}
function playtimeLabel(min, secs) {
  min = Number(min) || 0;
  secs = Number(secs) || 0;
  if (min <= 0 && secs <= 0) return "0 h";
  if (min < 1) return "<1 min";
  if (min < 60) return nf.format(Math.round(min)) + " min";
  const hours = min / 60;
  if (hours < 100) return hours.toFixed(1) + " h";
  return nf.format(Math.round(hours)) + " h";
}
/* Whole-hour totals, except that under an hour shows minutes. */
function totalLabel(min) {
  return min > 0 && min < 60 ? playtimeLabel(min).replace("<", "&lt;") : nf.format(Math.round((min || 0) / 60)) + " h";
}
/* Phone sub line under a Most played game. No last played date means no date text. */
function mpSub(g, week) {
  return [week ? `${totalLabel(g.total_min)} total` : "", g.last_played_at ? lastPlayed(g.last_played_at) : ""].filter(Boolean).join(" · ");
}
function releaseYear(s) {
  const m = String(s || "").match(/(19|20)\d{2}/);
  return m ? m[0] : String(s || "").trim();
}
function platLabel(s) {
  const parts = String(s || "").split(/\s*,\s*/).map(x => x.trim()).filter(Boolean);
  return parts.find(x => /windows/i.test(x)) || parts[0] || "Windows";
}
function newsItems(news) {
  const items = [];
  (news || []).forEach(n => items.push({ at: n.at, url: n.url || ("/news/" + (n.slug || "")), title: cleanNewsTitle(n.title), summary: cleanSummary(n.summary), image: n.image, kind: "News", pinned: !!n.pinned }));
  items.sort((a, b) => (b.pinned - a.pinned) || (new Date(b.at) - new Date(a.at)));
  const seen = new Set();
  return items.filter(it => { const k = (it.title || "") + "|" + (it.at || ""); if (seen.has(k)) return false; seen.add(k); return true; }).slice(0, 3);
}
function newsDate(at) {
  try { return typeof at === "string" && /^\d{4}-\d{2}-\d{2}$/.test(at) ? fullDay(at) : fullDate.format(new Date(at)); } catch (e) { return ""; }
}
async function loadNewsBundle(h) {
  return newsItems(h && h.news);
}
function geoEmblem(tier) {
  if (tier === "ruby") return `<svg class="emb" viewBox="0 0 32 32" aria-hidden="true"><path d="M9 4h14l6 8-13 16L3 12z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/><path d="M3 12h26M9 4l3 8 4 16 4-16 3-8M12 12l4-8 4 8" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`;
  if (tier === "cobalt") return `<svg class="emb" viewBox="0 0 32 32" aria-hidden="true"><path d="M16 3 28 9.5v13L16 29 4 22.5v-13z" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M16 9.5 22.5 13v6L16 22.5 9.5 19v-6z" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`;
  if (tier === "plat" || tier === "platinum") return `<svg class="emb" viewBox="0 0 32 32" aria-hidden="true"><path d="M16 3 27 7v9c0 6.5-4.6 11-11 13C9.6 27 5 22.5 5 16V7z" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M16 7.5 18.4 12.6l5.6.6-4.2 3.8 1.2 5.5L16 19.7l-5 2.8 1.2-5.5L8 13.2l5.6-.6z" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`;
  return `<svg class="emb" viewBox="0 0 32 32" aria-hidden="true"><path d="M11 3h10l-2.5 8h-5z" fill="none" stroke="currentColor" stroke-width="1.4"/><circle cx="16" cy="20" r="8.5" fill="none" stroke="currentColor" stroke-width="1.6"/><circle cx="16" cy="20" r="4.5" fill="none" stroke="currentColor" stroke-width="1.2"/></svg>`;
}

/* Recent games for the signed-in home: newest sessions first, else the profile's games. */
function recentGamesOf(wk, mineP, recentP) {
  const gameById = Object.fromEntries([].concat((mineP && mineP.games) || [], (recentP && recentP.games) || []).map(g => [g.game_id, g]));
  ((wk && wk.games) || []).forEach(g => {
    const cur = gameById[g.game_id] || { game_id: g.game_id, name: g.name, total_min: 0 };
    gameById[g.game_id] = { ...cur, tenths_7d: cur.tenths_7d || g.tenths || 0, minutes_7d: cur.minutes_7d || g.minutes || 0, last_played_at: cur.last_played_at || g.last_played_at };
  });
  const recentGames = [];
  const seenRecent = new Set();
  const lastSession = {};
  ((mineP && mineP.recent) || []).forEach(r => {
    if (r.game_id && lastSession[r.game_id] == null) lastSession[r.game_id] = r.duration_s;
    if (!r.game_id || seenRecent.has(r.game_id)) return;
    seenRecent.add(r.game_id);
    const g = gameById[r.game_id] || { game_id: r.game_id, name: r.game_name, total_min: 0, tenths_7d: 0 };
    recentGames.push({ ...g, last_played_at: r.ended_at || g.last_played_at, session_s: r.duration_s });
  });
  if (!recentGames.length) ((mineP && mineP.games) || []).slice().sort((a, b) => new Date(b.last_played_at || 0) - new Date(a.last_played_at || 0)).forEach(g => recentGames.push({ ...g, session_s: lastSession[g.game_id] }));
  return recentGames.slice(0, 6);
}

/* "Your week" card on the signed-in home. With no hours in the past 7 days the middle column
   says what to do next: "never" (no desktop app yet), "closed" (not running) or "idle"
   (running, nothing played). If the week's hours or the app state didn't load, the normal
   chart stays, so nobody with the app is told to download it. */
function weekCardHtml({ u, h, wk, mineP, recentP, deviceOn }) {
  const pres = mineP && mineP.presence;
  const line = presenceLine(pres);
  const client = (h.me && h.me.client) || null;
  const clientState = (client && client.state) || "";
  const tracking = clientState === "tracking";
  const connected = clientState === "connected" || tracking;
  const appVer = (client && client.version) || "";
  const trackLabel = tracking ? "Tracking" : connected ? "Connected" : "Not connected";
  const appLine = appVer ? `Desktop app v${esc(appVer)}` : "Desktop app";
  const weekReady = !!(wk && Array.isArray(wk.days) && wk.days.length);
  const profileDays = !weekReady && mineP && mineP.overall && Array.isArray(mineP.overall.days) && mineP.overall.days.length ? weekDays(mineP) : null;
  const days = weekReady ? wk.days : (profileDays || []);
  const otherTenths = mineP && mineP.overall && mineP.overall.tenths_7d != null ? mineP.overall.tenths_7d : (h.me && h.me.tenths_7d != null ? h.me.tenths_7d : null);
  const weekTenths = weekReady && wk.tenths != null ? wk.tenths : (otherTenths || 0);
  const weekKnown = (weekReady && wk.tenths != null) || otherTenths != null;
  let empty = "";
  if (weekKnown && !(weekTenths > 0)) {
    if (connected) empty = "idle";
    else if (clientState === "not_connected") {
      if (client.known || appVer || deviceOn) empty = "closed";
      else if (client.known === false) empty = "never";
    }
  }
  const range = (weekReady && wk.label) || (mineP && mineP.overall && mineP.overall.week_label) || "";
  const totalMin = (h.me && h.me.total_min) || (mineP && mineP.overall && mineP.overall.total_min) || 0;
  const newUser = !totalMin;
  const recentGames = recentGamesOf(wk, mineP, recentP);
  const mpWeek = ((wk && wk.games) || []).slice().sort((a, b) => b.seconds - a.seconds);
  const topH = (mpWeek[0] && mpWeek[0].seconds) || 1;
  const appStat = `<div class="appstat"><i class="sdot${connected ? "" : " off"}"></i><span>${appLine}</span><span class="trk${connected ? "" : " off"}">${trackLabel}</span></div>`;
  const EMPTY = {
    never: `<p>Install the app and your hours will show up here.</p>
        <a class="btn pri" href="/download">Download Fraglink</a>`,
    closed: `<p>Fraglink isn't running, so nothing is being tracked.</p>
        <p class="wk-hint">Open Fraglink from your Start menu or tray.</p>`,
    idle: `<p>Play a supported game to start tracking.</p>`
  };
  const columns = empty ? `<div class="mid"><div class="wk-act">
        ${EMPTY[empty]}
      </div></div>
      <div class="side">
        ${appStat}
      </div>` : `<div class="mid"><div class="lbl"><b>Hours per day</b><span>Past 7 days</span></div>
        <div class="bars">${barsHtml(days, 48)}</div>
        <div class="dl7">${(days.length ? days : DOW.map(d => ({ dow: d }))).map(d => `<span class="${dayStamp(d) ? "today" : ""}">${esc((d.dow || "").toUpperCase())}</span>`).join("")}</div>
      </div>
      <div class="side"><div class="lbl"><b>Most played · past 7 days</b><span>You</span></div>
        ${mpWeek.length ? mpWeek.slice(0, 4).map(g => `<div class="mpr">${icon(g.game_id, g.name)}<span>${esc(g.name)}</span><span class="h">${h1(g.tenths)}</span><div class="hb"><i style="width:${Math.max(4, Math.round(g.seconds / topH * 100))}%"></i></div></div>`).join("") : `<p class="empty-note">No playtime yet. Once the app is running, your games and hours for the past 7 days show up here.</p>`}
        ${appStat}
      </div>`;
  return `<section class="yw${newUser ? " empty" : ""}${empty ? " week-empty" : ""}">
    ${newUser ? "" : `<div class="art" style="background-image:url(${gartUrl((wk && wk.top_game && wk.top_game.game_id) || (recentGames[0] && recentGames[0].game_id) || "")})"></div><div class="fd"></div>`}
    <div class="in">
      <div class="me"><a class="av${newUser ? " init" : ""}" href="/u/${encodeURIComponent(u.handle)}" aria-label="View ${esc(u.display_name || u.handle)}'s profile">${newUser ? esc((u.display_name || u.handle || "?").slice(0, 1).toUpperCase()) : avatar(sessionAvatar(mineP, u), 64)}</a><div class="feat-id">
        <a class="nm" href="/u/${encodeURIComponent(u.handle)}">${esc(u.display_name || u.handle)} <small>@${esc(u.handle)}</small></a>
        <a class="go" href="/u/${encodeURIComponent(u.handle)}">View profile →</a>
        <div class="status${line && line.kind === "listen" ? " listen" : ""}">${line && line.kind === "listen" ? "" : `<i class="sdot${pres && pres.status !== "offline" && !newUser ? (line.kind === "playing" ? " now" : pres.status === "away" ? " away" : "") : " off"}"></i>`}<span>${newUser ? "Not tracking yet" : ((line && presenceHtml(line)) || "Online")}</span></div>
        <div class="hrs"><b>${tenthsH(weekTenths || 0)}</b><span>hrs · past 7 days</span></div>
        <div class="wl">${esc(range)}</div>
        ${weekReady && wk.prev_tenths != null && (weekTenths || 0) > 0 && weekTenths !== wk.prev_tenths ? `<div class="wow">${(weekTenths - wk.prev_tenths) >= 0 ? "↑" : "↓"} ${Math.abs((weekTenths - wk.prev_tenths) / 10).toFixed(1)} h vs previous 7 days</div>` : ""}
      </div></div>
      ${columns}
    </div></section>`;
}

/* Keeps the card current while the page stays open: once a minute while visible, on coming
   back to the tab and on live friend events. One refresh at a time; a late answer, or one
   for a different sign-in, is dropped. A failed refresh leaves the card as it is. */
const WEEK_POLL_MS = 60000, WEEK_EVENT_GAP_MS = 30000, WEEK_HUNG_MS = 30000;
let weekWatchStop = null;
function watchWeekCard(root, data, html) {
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
    if (token() !== owner || root.isConnected === false) { stop(); return; }
    const now = Date.now();
    if (document.visibilityState !== "visible" || now - lastStart < gap || (busySince && now - busySince < WEEK_HUNG_MS)) return;
    const n = ++seq;
    lastStart = busySince = now;
    try {
      const wk = await api("/home/week?tz=" + encodeURIComponent(TZ)).catch(() => null);
      if (!current(n) || !wk || !Array.isArray(wk.days) || !wk.days.length || wk.tenths == null) return;
      data.wk = wk;
      if (wk.client && data.h.me) data.h = { ...data.h, me: { ...data.h.me, client: wk.client } };
      /* presence, avatar and lifetime total: re-read every time so the presence stays current */
      {
        const p = await api("/users/" + encodeURIComponent(data.u.handle) + "/profile?limit=50&tz=" + encodeURIComponent(TZ)).catch(() => null);
        if (!current(n)) return;
        if (p) data.mineP = p;
      }
      await loadIcons([].concat((wk.games || []).map(g => g.game_id), wk.top_game ? [wk.top_game.game_id] : []));
      if (!current(n)) return;
      const next = weekCardHtml(data);
      const card = $(".yw", root);
      if (!card) { stop(); return; }
      if (next === shown) return;
      const t = document.createElement("template");
      t.innerHTML = next;
      const fresh = t.content.firstElementChild;
      const focused = card.contains(document.activeElement) ? document.activeElement.getAttribute("href") : null;
      card.replaceWith(fresh);
      syncPulse(fresh);
      shown = next;
      const again = focused && $$("a", fresh).find(a => a.getAttribute("href") === focused);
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

/* The order /friends/page lists them in (in a game, online, away, the rest; then by name), so a
   live update from /friends shows the same five as the first paint. */
function homeFriendOrder(list) {
  const rank = f => { const p = f.presence || {}, here = p.status === "online" || p.status === "away"; return here && p.game_name ? 0 : p.status === "online" ? 1 : p.status === "away" ? 2 : 3; };
  const name = f => String(f.display_name || "").toLowerCase();
  return (list || []).slice().sort((x, y) => rank(x) - rank(y) || (name(x) < name(y) ? -1 : name(x) > name(y) ? 1 : 0));
}
const homeGameIds = list => (list || []).slice(0, 5).map(f => f.presence && f.presence.game_id);
function homeFriendRows(list) {
  return (list || []).slice(0, 5).map(f => {
    const p = f.presence || { status: "offline" };
    const active = p.status === "online" || p.status === "away";
    const what = !active ? friendDescription({ ...p, status: "offline" }).html : p.game_name ? friendGameHtml(p.game_id, p.game_name) : listenText(p) ? listenStatusHtml(listenText(p)) : (p.status === "away" ? "Away" : "Online");
    const badge = f.avatar ? avatar(f.avatar, 36) : esc((f.display_name || f.handle || "?").slice(0, 1).toUpperCase());
    return `<div class="fi" data-fh="${esc(f.handle)}"><span class="favl fp-avatar">${badge}${friendDot({ presence: p }, true)}</span><div><div class="who"><a href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a></div><div class="what"><span>${what}</span></div></div><div class="when"></div></div>`;
  }).join("");
}

pages.home = async () => {
  fillDownload();
  const u = token() ? me() : null;
  const out = $("#home-out"), inn = $("#home-in");
  if (u) { if (out) out.hidden = true; if (inn) inn.hidden = false; }
  else { if (out) out.hidden = false; if (inn) inn.hidden = true; }
  let h;
  try { h = await api(homePath()); }
  catch (e) {
    const box = u ? inn : $("#home-out-main");
    if (box) box.innerHTML = `<p class="alert err">${esc(e.message)}</p>`;
    return;
  }
  const news = await loadNewsBundle(h);
  if (h.game_count != null) showGameCount(h.game_count);
  else fetchGameCount();

  if (!u) {
    const main = $("#home-out-main");
    const f = h.featured;
    let featProf = null;
    if (f && f.handle) {
      try { featProf = await api("/users/" + encodeURIComponent(f.handle) + "/profile?limit=8&tz=" + encodeURIComponent(TZ), { keepSession: true }); } catch (e) {}
    }
    (h.most_played || []).forEach(g => { if (g.game_id && g.icon_path && !(g.game_id in iconCache)) iconCache[g.game_id] = g.icon_path; });
    const ids = [].concat((h.most_played || []).map(g => g.game_id), f && f.top_games ? f.top_games.map(g => g.game_id) : []);
    await loadIcons(ids);
    const days = featProf ? weekDays(featProf) : [];
    const range = (featProf && featProf.overall && featProf.overall.week_label) || "";
    const feat = f ? `<section class="blk"><div class="sh"><h2>Featured player</h2></div>
      <div class="player"><div class="art" style="background-image:url(${gartUrl((f.top_games && f.top_games[0] && f.top_games[0].game_id) || "wow")})"></div><div class="fd"></div><div class="grain" style="opacity:.10"></div>
      <div class="l">${avatar(f.avatar, 104)}<div class="feat-id">
        <h3><a href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a><small>@${esc(f.handle)}</small></h3>
        ${f.presence && listenText(f.presence) && !f.presence.game_name ? `<div class="listen">${listenStatusHtml(listenText(f.presence))}</div>` : ""}
        <div class="meta">${[f.member_since ? "Member since " + fullDate.format(new Date(f.member_since)) : "", f.location ? esc(f.location) : (f.country ? esc(countryName(f.country)) : "")].filter(Boolean).join(" · ")}</div>
        <div class="pk">
          <div><b>${nf.format(Math.round((f.total_min || 0) / 60))}<small>hrs</small></b><span>Total hours</span></div>
          <div><b>${f.tenths_7d != null ? tenthsH(f.tenths_7d) : hrsShort(f.minutes_7d)}</b><span>Past 7 days</span></div>
          <div><b>${nf.format(f.games || 0)}</b><span>Games</span></div>
        </div>
        <a class="btn feat-view" href="/u/${encodeURIComponent(f.handle)}"><span class="feat-view-d">View ${esc(f.display_name || f.handle)}'s profile →</span><span class="feat-view-m">View profile</span></a>
      </div></div>
      <div class="r"><div class="rh"><b>Most played</b><span>All time</span></div>
        ${(f.top_games || []).map(g => `<div class="grow">${icon(g.game_id, g.name)}<span>${esc(g.name)}</span><span class="h">${hrsShort(g.minutes)} h</span></div>`).join("")}
        ${days.length ? `<div class="week"><div class="wh"><b>Past 7 days</b><span>${esc(range)} · <span class="tot">${f.tenths_7d != null ? h1(f.tenths_7d) : ""}</span></span></div><div class="bars">${barsHtml(days, 50)}</div><div class="dl7">${days.map(d => `<span class="${dayStamp(d) ? "today" : ""}">${d.dow}</span>`).join("")}</div></div>` : ""}
      </div></div></section>` : "";
    const mp = (h.most_played || []).slice(0, 6);
    const topH = (mp[0] && (mp[0].minutes || 0)) || 1;
    const trend = mp.length ? `<section class="blk"><div class="sh"><h2>Most played · past 7 days</h2><a class="more" href="/games">All games →</a></div>
      <div class="trend"><div class="tt"><table>
        <thead><tr><th class="rk">#</th><th>Game</th><th class="bar">Relative activity</th><th class="n">Hours · past 7 days</th></tr></thead>
        <tbody id="trendrows">${mp.map((g, i) => `<tr class="${i ? "" : "on"}" data-rank="${i + 1}" data-id="${esc(g.game_id)}" data-name="${esc(g.name)}" data-hours="${((g.minutes || 0) / 60).toFixed(1)}" data-slug="${esc(g.slug || "")}"><td class="rk">${String(i + 1).padStart(2, "0")}</td><td class="g">${icon(g.game_id, g.name)}${esc(g.name)}</td><td class="bar"><div class="hb"><i style="width:${Math.max(3, Math.round((g.minutes || 0) / topH * 100))}%"></i></div></td><td class="n">${((g.minutes || 0) / 60).toFixed(1)} h</td></tr>`).join("")}</tbody>
        <tfoot><tr><td colspan="4">Hours played by Fraglink members over the past 7 days${range ? " · " + esc(range) : ""}</td></tr></tfoot>
      </table></div>
      <div class="art-panel" id="artpanel"><div class="pic"><img id="ap-img" src="${gartUrl(mp[0].game_id)}" alt=""><span class="rk" id="ap-rk">#1 · PAST 7 DAYS</span><div class="nm" id="ap-nm">${esc(mp[0].name)}</div></div>
        <div class="info">${gameMetaHtml(mp[0])}<div class="nums"><div><b><span id="ap-nhrs">${((mp[0].minutes || 0) / 60).toFixed(1)}</span><small>h</small></b><span>Past 7 days</span></div><div><b id="ap-share">#1</b><span>Rank</span></div></div>
        <a class="vg" id="ap-link" href="${gameHref(mp[0].game_id, mp[0].name, mp[0].slug)}">View game →</a></div></div></div></section>` : "";
    const n0 = news[0], restN = news.slice(1, 3);
    const newsClass = news.length <= 1 ? "news news-one" : news.length === 2 ? "news news-two" : "news";
    const newsHtml = news.length ? `<section class="blk"><div class="sh"><h2>Latest news</h2><a class="more" href="/news">More news →</a></div>
      <div class="${newsClass}">${n0 ? `<a class="nf" href="${esc(n0.url)}"><div class="im">${newsThumb(n0.image)}<span class="tag feat">Featured</span></div><div class="bd"><div class="d">${esc(newsDate(n0.at))} · ${esc(n0.kind)}</div><h3>${esc(n0.title)}</h3>${n0.summary ? `<p>${esc(n0.summary)}</p>` : ""}<span class="rm">Read more →</span></div></a>` : ""}
      ${news.length === 2 && news[1] ? `<a class="nf" href="${esc(news[1].url)}"><div class="im">${newsThumb(news[1].image)}</div><div class="bd"><div class="d">${esc(newsDate(news[1].at))} · ${esc(news[1].kind)}</div><h3>${esc(news[1].title)}</h3>${news[1].summary ? `<p>${esc(news[1].summary)}</p>` : ""}<span class="rm">Read more →</span></div></a>` : ""}
      ${news.length >= 3 && restN.length ? `<div class="nlist">${restN.map(n => `<a class="nr" href="${esc(n.url)}"><div class="th">${newsThumb(n.image)}</div><div class="tx"><div class="d">${esc(newsDate(n.at))} · ${esc(n.kind)}</div><h4>${esc(n.title)}</h4>${n.summary ? `<p>${esc(n.summary)}</p>` : ""}<span class="rm">Read more →</span></div></a>`).join("")}</div>` : ""}</div></section>` : "";
    if (main) main.innerHTML = feat + trend + newsHtml;
    startIntro(main, "home-out", ".player .pk > div:not(:last-child) > b");
    const rows = $$("#trendrows tr");
    const show = tr => {
      rows.forEach(r => r.classList.toggle("on", r === tr));
      const img = $("#ap-img"); if (img) { img.src = gartUrl(tr.dataset.id); img.alt = tr.dataset.name; }
      $("#ap-rk").textContent = "#" + tr.dataset.rank + " · PAST 7 DAYS";
      $("#ap-nm").textContent = tr.dataset.name;
      $("#ap-hrs").textContent = tr.dataset.hours + " h · past 7 days";
      $("#ap-nhrs").textContent = tr.dataset.hours;
      $("#ap-share").textContent = "#" + tr.dataset.rank;
      $("#ap-link").href = gameHref(tr.dataset.id, tr.dataset.name, tr.dataset.slug);
      const meta = $("#ap-meta");
      if (meta) meta.outerHTML = gameMetaHtml(mp.find(g => g.game_id === tr.dataset.id) || {});
    };
    rows.forEach(r => { r.addEventListener("mouseenter", () => show(r)); r.addEventListener("click", () => { show(r); const href = gameHref(r.dataset.id, r.dataset.name, r.dataset.slug); if (href) location.href = href; }); });
    return;
  }

  let wk = null, fl = null, mineP = null, recentP = null, meFull = null, sess = null, ms = null;
  [wk, fl, mineP, recentP, meFull, sess] = await Promise.all([
    api("/home/week?tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/friends/page?limit=30").catch(() => null),
    api("/users/" + encodeURIComponent(u.handle) + "/profile?limit=50&tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/users/" + encodeURIComponent(u.handle) + "/profile?show=games&sort=recent&limit=20&tz=" + encodeURIComponent(TZ)).catch(() => null),
    api("/me").catch(() => null),
    api("/me/sessions").catch(() => null)
  ]);
  ms = mineP && mineP.milestones;
  (h.most_played || []).forEach(g => { if (g.game_id && g.icon_path && !(g.game_id in iconCache)) iconCache[g.game_id] = g.icon_path; });
  const ids = [].concat(
    (h.most_played || []).map(g => g.game_id),
    wk && wk.games ? wk.games.map(g => g.game_id) : [],
    mineP && mineP.games ? mineP.games.map(g => g.game_id) : [],
    recentP && recentP.games ? recentP.games.map(g => g.game_id) : [],
    mineP && mineP.recent ? mineP.recent.map(r => r.game_id) : [],
    homeGameIds(fl && fl.friends)
  );
  await loadIcons(ids);
  const totalMin = (h.me && h.me.total_min) || (mineP && mineP.overall && mineP.overall.total_min) || 0;
  const newUser = !totalMin;
  if (newUser && (wk && wk.seconds)) { /* tracking started */ }
  const played = !!(totalMin || (wk && wk.seconds) || (mineP && mineP.recent && mineP.recent.length));
  const deviceSession = sess && (sess.sessions || []).find(x => x.kind === "device");
  const deviceOn = !!deviceSession;
  const hideOb = played || deviceOn || localStorage.getItem(OB_HIDE) === "1";
  const connected = ["connected", "tracking"].includes(h.me && h.me.client && h.me.client.state);
  const friends = (fl && fl.friends) || [];
  const nFriends = (fl && (fl.all || friends.length)) || 0;
  const recentGames = recentGamesOf(wk, mineP, recentP);
  const comm = (h.most_played || []).slice(0, 6);
  const commTop = (comm[0] && comm[0].minutes) || 1;
  const newsSide = news.slice(0, 3).map(n => `<a href="${esc(n.url)}"><div class="th">${newsThumb(n.image)}</div><div><div class="d">${esc(newsDate(n.at))} · ${esc(n.kind)}</div><h4>${esc(n.title)}</h4></div></a>`).join("");
  const earned = (ms && ms.earned) || 0, mtotal = (ms && ms.total) || 46, pct = mtotal ? Math.round(earned * 100 / mtotal) : 0;
  const closest = ms && ((typeof ms.closest === "object" && ms.closest) || (ms.catalog || []).find(x => x.closest) || (ms.catalog || []).find(x => x.key === ms.closest));
  const latestRel = await latest().catch(() => null);

  const onboard = (!hideOb && newUser) ? `<section class="onboard card">
    <div class="ob-h"><div><h1>Get started with Fraglink</h1><p>Install Fraglink and start playing. We'll take care of tracking your hours.</p></div>
      <div class="ob-meta"><span class="ob-prog">${deviceOn ? "1" : "0"} of 3 done</span><button type="button" class="ob-dismiss" data-ob-hide>Dismiss</button></div></div>
    <ol class="steps">
      <li><span class="n">1</span><div><b>Download the Windows tray app</b><p>Install Fraglink and sign in as ${esc(u.display_name || u.handle)}. It sits in the tray and tracks in the background.</p><a class="btn pri sm" data-dl href="/download">Download for Windows</a></div></li>
      <li><span class="n">2</span><div><b>Play any PC game or import WoW /played</b><p>Fraglink spots the game you're playing. Already have WoW hours? Import them with the /played addon.</p><a class="lnk" href="/connect/wow">How to import /played →</a></div></li>
      <li><span class="n">3</span><div><b>Add friends and gaming preferences <span class="mut">(optional)</span></b><p>You can add friends by username and set genres, region and when you usually play whenever you like.</p><a class="lnk" href="/settings">Set gaming preferences →</a></div></li>
    </ol></section>` : "";

  const friendRows = homeFriendRows(friends);

  const weekData = { u, h, wk, mineP, recentP, deviceOn };
  const weekCard = weekCardHtml(weekData);

  inn.innerHTML = `<div class="wrap">${onboard}${weekCard}
    <div class="homegrid"><div class="hcol">
      <section class="card friends"><div class="ch friends-ch"><h2>Friends <span class="friends-n">(${nFriends})</span></h2>
        ${nFriends ? `<div class="pills friends-filters"><button type="button" class="on" data-ff="all">All</button><button type="button" data-ff="online">Online</button><button type="button" data-ff="game">In game</button></div>` : ""}
        <button class="btn sm friends-add" type="button" data-add-friend>+ Add friend</button></div>
        ${nFriends ? `<div class="feed" data-friends>${friendRows}</div>` : `<div class="fempty fempty-compact"><p>You haven't added any friends yet.</p><form class="fsearch" action="/friends" hidden data-friend-search><input class="inp" name="q" placeholder="Search by username"><button class="btn pri" type="submit">Add friend</button></form></div>`}
      </section>
      <section class="card"><div class="ch"><h2>Your recent games</h2><a class="more" href="/u/${encodeURIComponent(u.handle)}">All my games →</a></div>
        ${recentGames.length ? `<table class="ct"><thead><tr><th>Game</th><th class="n">Last played</th><th class="n">Past 7 days</th><th class="n">Total</th></tr></thead><tbody>
          ${recentGames.map(g => `<tr class="rg-row"><td class="g"><div class="gi">${icon(g.game_id, g.name, "ic")}<div>${gameLink(g.game_id, g.name)}<span class="rg-m">${tableValue(g.last_played_at ? dayLabel(g.last_played_at) : "–")}</span></div></div></td><td class="n rg-when">${tableValue(g.last_played_at ? dayLabel(g.last_played_at) : "–")}</td><td class="n rg-week">${tableValue(weekHours(g))}</td><td class="n rg-tot">${tableValue(playtimeLabel(g.total_min, g.session_s))}</td></tr>`).join("")}
        </tbody></table>` : `<div class="gempty"><p>No games tracked yet.</p><span>Play a PC game with the app running, or import your WoW /played hours.</span></div>`}
      </section>
      <section class="card"><div class="ch"><h2>Most played · past 7 days</h2><span class="sub2">All Fraglink members</span><a class="more" href="/games">All games →</a></div>
        <table class="ct"><thead><tr><th class="rk">#</th><th>Game</th><th class="bar">Relative activity</th><th class="n">Hours · past 7 days</th></tr></thead><tbody>
          ${comm.map((g, i) => `<tr><td class="rk">${String(i + 1).padStart(2, "0")}</td><td class="g"><div class="gi">${icon(g.game_id, g.name, "ic")}${esc(g.name)}</div></td><td class="bar"><div class="hb"><i class="${i ? "" : "top"}" style="width:${Math.max(3, Math.round((g.minutes || 0) / commTop * 100))}%"></i></div></td><td class="n">${((g.minutes || 0) / 60).toFixed(1)} h</td></tr>`).join("")}
        </tbody></table>
      </section>
    </div>
    <aside class="hcol">
      <section class="card"><div class="ch"><h2>Latest news</h2><a class="more" href="/news">More news →</a></div><div class="nside">${newsSide || `<p class="empty" style="padding:16px">No news yet.</p>`}</div></section>
      ${ms ? `<section class="card"><div class="ch"><h2>Milestones</h2><a class="more" href="/u/${encodeURIComponent(u.handle)}/milestones">All milestones →</a></div>
        <div class="mss"><div class="milestone-summary__heading"><span><b>${earned}</b> of ${mtotal} earned</span><span>${pct}%</span></div>
        <div class="msbar"><i style="width:${pct}%"></i></div>
        ${closest ? `<div class="nx"><span>Next up</span><b>${esc(closest.title || "")}</b></div><div class="hb"><i style="width:${closest.progress || 0}%"></i></div><div class="row"><span class="num">${esc(closest.line || closest.detail || "")}</span><span class="num">${closest.progress || 0}%</span></div>` : ""}
        ${(ms.items || []).slice(0, 3).map(it => `<div class="milestone-summary__earned"><span class="tier ${esc((it.tier || "").toLowerCase())}">${esc(it.tier || "")}</span><b>${esc(it.title)}</b></div>`).join("")}
        </div></section>` : ""}
      <section class="card"><div class="ch"><h2>Quick actions</h2></div><div class="qa">
        ${connected ? "" : `<a href="/download"><span>Download${latestRel && latestRel.version ? " Fraglink" : " Fraglink"}<span class="s">Windows 10 &amp; 11${latestRel && latestRel.version ? " · v" + esc(latestRel.version) : ""}</span></span><span class="ar">→</span></a>`}
        <a href="/u/${encodeURIComponent(u.handle)}"><span>View profile<span class="s">See your public profile</span></span><span class="ar">→</span></a>
        <a href="/connect/wow"><span>Import WoW /played<span class="s">Bring your World of Warcraft hours in</span></span><span class="ar">→</span></a>
        <a href="/settings"><span>Edit profile<span class="s">Details, preferences and gaming rig</span></span><span class="ar">→</span></a>
        <a href="/settings#connections"><span>Connected accounts<span class="s">Steam, Battle.net, Discord and Spotify</span></span><span class="ar">→</span></a>
      </div></section>
    </aside></div></div>`;

  let shownFriends = friends, friendPaint = 0;
  const filterFriends = () => {
    const on = $("[data-ff].on", inn), mode = on ? on.dataset.ff : "all";
    $$("[data-friends] .fi", inn).forEach((row, i) => {
      const f = shownFriends[i], p = (f && f.presence) || {};
      const online = p.status && p.status !== "offline";
      const game = !!p.game_name;
      row.hidden = mode === "online" ? !online : mode === "game" ? !game : false;
    });
  };
  $$("[data-ff]", inn).forEach(b => b.addEventListener("click", () => {
    $$("[data-ff]", inn).forEach(x => x.classList.toggle("on", x === b));
    filterFriends();
  }));
  onFriendsLive(async live => {
    const raw = live.list && live.list.friends, feed = $("[data-friends]", inn);
    if (!raw || !feed) return;
    const list = homeFriendOrder(raw);
    const n = ++friendPaint;
    await loadIcons(homeGameIds(list));
    if (n !== friendPaint || !feed.isConnected) return; // a newer update is on its way
    const focused = feed.contains(document.activeElement) ? document.activeElement.getAttribute("href") : null;
    shownFriends = list;
    patchFriendRows(feed, homeFriendRows(list));
    const count = $(".friends-n", inn); if (count) count.textContent = `(${live.list.all || list.length})`;
    filterFriends();
    const again = focused && $$("a", feed).find(a => a.getAttribute("href") === focused);
    if (again) again.focus({ preventScroll: true });
  });
  const obHide = $("[data-ob-hide]", inn);
  if (obHide) obHide.addEventListener("click", () => { localStorage.setItem(OB_HIDE, "1"); const box = $(".onboard", inn); if (box) box.remove(); });
  const addFriend = $("[data-add-friend]", inn);
  if (addFriend) addFriend.addEventListener("click", () => {
    const form = $("[data-friend-search]", inn);
    if (form && form.hidden) { form.hidden = false; const inp = $("input", form); if (inp) inp.focus(); return; }
    location.href = "/friends";
  });
  fillDownload();
  startIntro(inn, "home", ".yw .hrs > b");
  syncPulse(inn);
  watchWeekCard(inn, weekData, weekCard);
};

/* Every [data-game-count] keeps its HTML fallback unless a count arrives. */
function showGameCount(n) {
  if (n == null || n === "") return;
  $$("[data-game-count]").forEach(el => { el.textContent = nf.format(n); });
}
function fetchGameCount() {
  fetch(API + "/games/count").then(r => r.ok ? r.json() : null).then(d => { if (d) showGameCount(d.total); }).catch(() => {});
}

pages.download = async () => {
  fillDownload();
  fetchGameCount();
  const copyBtn = $("[data-copy-dl]");
  if (copyBtn && !copyBtn._wired) {
    copyBtn._wired = 1;
    copyBtn.addEventListener("click", async () => {
      const link = "https://playfraglink.com/download";
      try { await navigator.clipboard.writeText(link); } catch (e) {
        const i = document.createElement("input"); i.value = link; document.body.appendChild(i); i.select();
        try { document.execCommand("copy"); } catch (x) {}
        i.remove();
      }
      copyBtn.textContent = "Copied!";
      setTimeout(() => { copyBtn.textContent = "Copy download link"; }, 1600);
    });
  }
  const box = $("[data-dl-notes]");
  if (!box) return;
  try {
    const d = await changelog();
    const apps = (d.entries || []).filter(e => e.area === "App").slice(0, 2);
    const sites = (d.entries || []).filter(e => e.area !== "App").slice(0, 1);
    const notes = apps.concat(apps.length < 2 ? sites : []).slice(0, 2);
    if (!notes.length) { box.innerHTML = `<article class="card note"><div class="nh"><b>Release notes</b></div><p class="empty">Release notes will show here when they are available. <a href="/changelog">View changelog</a>.</p></article>`; return; }
    const shortNote = s => {
      let t = String(s || "").replace(/^\s*[-*+]\s+/, "").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/\*\*|`/g, "").trim();
      t = t.replace(/^Listening to:\s*/i, "").replace(/^Milestone unlock alerts[:\s]*/i, "");
      if (t.length > 88) t = t.slice(0, 85).replace(/\s+\S*$/, "") + "…";
      return t;
    };
    box.innerHTML = notes.map(e => {
      /* up to four lines in all, each under its heading; a Markdown section is one string of lines */
      let left = 4;
      const groups = CL_PARTS.map(([h, k]) => {
        const lines = (e[k] || []).join("\n").split("\n").map(shortNote).filter(Boolean).slice(0, left);
        left -= lines.length;
        return lines.length ? `<h4>${h}</h4><ul>${lines.map(i => `<li>${esc(i)}</li>`).join("")}</ul>` : "";
      }).join("");
      const ver = e.version ? (String(e.version).startsWith("v") ? e.version : "v" + e.version) : (e.label ? clMonth(e) : "App");
      const when = e.date ? (CL_MONTH_ENTRIES.has(e.date) ? clMonth(e) : shortDay(e.date)) : (e.label || "");
      return `<article class="card note"><div class="nh"><b>${esc(ver)}</b><span>${esc(when)}</span></div>${groups}<a class="rm" href="/changelog">Full release notes →</a></article>`;
    }).join("");
  } catch (e) {
    box.innerHTML = `<article class="card note"><div class="nh"><b>Release notes</b></div><p class="empty">Couldn't load release notes. <a href="/changelog">View changelog</a>.</p></article>`;
  }
};

pages.games = async () => {
  const root = document.querySelector(".games-page");
  if (!root) return;
  const list = $("[data-list]", root), pager = $("[data-pager]", root);
  const q = $("#games-q", root), genreSel = $("#games-genre", root), sortSel = $("#games-sort", root);
  const form = $("#games-req", root), askOut = $(".g-ask-out", root);
  const PER = 18;
  let all = [], hours = {}, genres = {}, plats = {}, page = 1, view = "list";
  const fold = s => (s || "").toLowerCase();
  try {
    const [cat, tab] = await Promise.all([
      fetch(API + "/games/catalogue").then(r => { if (!r.ok) throw new Error("Could not load the games list."); return r.json(); }),
      api("/games/tab").catch(() => ({ most_played: [], ranked: [] }))
    ]);
    all = (cat.games || []).map(g => Array.isArray(g) ? { id: g[0], name: g[1], appid: g[2], slug: g[3], genre: genreLabel(g[4]), plat: platLabel(g[5]), aliases: g[6] || [] } : { ...g, genre: genreLabel(g.genre), plat: platLabel(g.plat), aliases: g.aliases || [] });
    (tab.ranked || tab.most_played || []).forEach(g => { hours[g.game_id] = g.minutes || 0; });
    all.forEach(g => {
      const extra = (g.aliases || []).reduce((n, id) => n + (hours[id] || 0), 0);
      if (extra) hours[g.id] = (hours[g.id] || 0) + extra;
    });
    all.forEach(g => { if (g.genre && g.genre !== "—") genres[g.genre] = 1; });
    const glist = Object.keys(genres).sort();
    const singles = {};
    Object.keys(genres).forEach(label => genreParts(label).forEach(g => { singles[g] = 1; }));
    const glistSingle = Object.keys(singles).sort();
    if (genreSel) genreSel.innerHTML = `<option value="">All genres</option>` + glistSingle.map(g => `<option value="${esc(g)}">${esc(g)}</option>`).join("");
    const gameTotal = all.length || cat.total || 0;
    $$("[data-game-count]").forEach(el => { el.textContent = nf.format(gameTotal); });
    if (q) q.placeholder = "Search " + nf.format(gameTotal) + " supported games";
  } catch (e) {
    list.innerHTML = `<p class="alert err" style="margin:18px">${esc(e.message)}</p>`;
    pager.hidden = true;
    return;
  }
  const filtered = () => {
    const term = fold((q && q.value) || "");
    const gen = genreSel && genreSel.value;
    let rows = all.filter(g => (!term || fold(g.name).includes(term) || fold(g.id).includes(term) || (g.aliases || []).some(a => fold(a).includes(term))) && genreMatches(g.genre, gen));
    const sort = (sortSel && sortSel.value) || "week";
    if (sort === "name") rows.sort((a, b) => a.name.localeCompare(b.name));
    else {
      const hot = rows.filter(g => (hours[g.id] || 0) > 0).sort((a, b) => (hours[b.id] || 0) - (hours[a.id] || 0) || a.name.localeCompare(b.name));
      const cold = rows.filter(g => !(hours[g.id] > 0)).sort((a, b) => a.name.localeCompare(b.name));
      rows = hot.concat(cold);
    }
    return rows;
  };
  let painted = 0;
  const render = () => {
    const mine = ++painted;
    const rows = filtered();
    const pagesN = Math.max(1, Math.ceil(rows.length / PER));
    if (page > pagesN) page = pagesN;
    const slice = rows.slice((page - 1) * PER, page * PER);
    const top = Math.max(1, ...rows.map(g => hours[g.id] || 0));
    const weeklySort = ((sortSel && sortSel.value) || "week") === "week";
    if (view === "grid") {
      list.innerHTML = `<div class="ggrid">${slice.map(g => `<a class="gcard" href="${gameHref(g.id, g.name, g.slug)}"><div class="art" style="background-image:url(${gartUrl(g.id)})"></div><div class="bd"><b>${esc(g.name)}</b><span>${esc(g.genre || "Windows")} · ${hours[g.id] ? ((hours[g.id] / 60).toFixed(1) + " h · past 7 days") : "No hours in the past 7 days"}</span></div></a>`).join("") || `<p class="empty">No games match.</p>`}</div>`;
    } else {
      list.innerHTML = `<table class="ct gl"><thead><tr><th class="rk">#</th><th>Game</th><th class="gen">Genre</th><th class="plat">Platform</th><th class="bar">Relative activity</th><th class="n">Hours · past 7 days</th></tr></thead><tbody>
        ${slice.map((g, i) => {
          const idx = (page - 1) * PER + i;
          const mins = hours[g.id] || 0;
          const ranked = weeklySort && mins > 0;
          const rank = ranked ? String(idx + 1).padStart(2, "0") : "";
          // Phone sub-line: "Windows" alone adds nothing once there is a genre.
          const genre = g.genre && g.genre !== "—" ? g.genre : "";
          const sub = genre ? (!g.plat || g.plat === "Windows" ? genre : genre + " · " + g.plat) : g.plat || "Windows";
          return `<tr><td class="rk">${rank}</td><td class="g"><div class="gi">${icon(g.id, g.name, "ic")}<span class="gname-m">${gameLink(g.id, g.name, g.slug)}<span class="gsub-m">${esc(sub)}</span></span></div></td><td class="gen">${esc(g.genre || "—")}</td><td class="plat">${esc(g.plat || "Windows")}</td><td class="bar"><div class="hb">${mins ? `<i class="${idx === 0 && ranked ? "top" : ""}" style="width:${Math.max(3, Math.round(mins / top * 100))}%"></i>` : ""}</div></td><td class="n${mins ? "" : " dim"}">${mins ? (mins / 60).toFixed(1) + " h" : "–"}</td></tr>`;
        }).join("") || `<tr><td colspan="6" class="empty">No games match.</td></tr>`}
      </tbody></table>`;
      // Rows show at once with letters; icons fill in when they arrive.
      loadIcons(slice.map(g => g.id)).then(() => {
        if (mine !== painted) return;
        $$("table.gl td.g > .gi", list).forEach((box, i) => {
          const g = slice[i];
          if (g && iconCache[g.id] && box.firstElementChild) box.firstElementChild.outerHTML = icon(g.id, g.name, "ic");
        });
      });
    }
    const from = rows.length ? (page - 1) * PER + 1 : 0, to = Math.min(page * PER, rows.length);
    pager.hidden = false;
    pager.style.visibility = "";
    pager.removeAttribute("aria-hidden");
    pager.innerHTML = `<span class="pginfo pginfo-d">${nf.format(from)}–${nf.format(to)} of ${nf.format(rows.length)}</span><div class="pgs pgs-d">
      <button type="button" class="pg" data-p="${page - 1}" ${page <= 1 ? "disabled" : ""}>‹ Prev</button>
      ${Array.from({ length: pagesN }, (_, i) => i + 1).filter(n => n === 1 || n === pagesN || Math.abs(n - page) <= 1).map((n, i, arr) => `${i && n - arr[i - 1] > 1 ? `<span class="pg dim">…</span>` : ""}<button type="button" class="pg${n === page ? " on" : ""}" data-p="${n}">${n}</button>`).join("")}
      <button type="button" class="pg" data-p="${page + 1}" ${page >= pagesN ? "disabled" : ""}>Next ›</button></div>
      <div class="pgs-m"><button type="button" class="pg" data-p="${page - 1}" ${page <= 1 ? "disabled" : ""}>Previous</button><span>${page} of ${pagesN}</span><button type="button" class="pg" data-p="${page + 1}" ${page >= pagesN ? "disabled" : ""}>Next</button></div>`;
  };
  const reset = () => { page = 1; render(); };
  if (q) q.addEventListener("input", reset);
  if (genreSel) genreSel.addEventListener("change", reset);
  if (sortSel) sortSel.addEventListener("change", reset);
  $$("[data-view]", root).forEach(b => b.addEventListener("click", () => { view = b.dataset.view; $$("[data-view]", root).forEach(x => x.classList.toggle("on", x === b)); render(); }));
  pager.addEventListener("click", e => { const b = e.target.closest("[data-p]"); if (!b || b.disabled) return; page = Number(b.dataset.p); render(); window.scrollTo(0, 0); });
  render();
  startIntro(list, "games");

  const signedIn = !!(token() && me());
  if (form) form.hidden = !signedIn;
  if (askOut) askOut.hidden = signedIn;
  const askToggle = $("[data-ask-toggle]", root), askBox = $("#request-game", root);
  if (askToggle && askBox) askToggle.addEventListener("click", () => {
    const open = askBox.hidden;
    askBox.hidden = !open;
    askToggle.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) askBox.scrollIntoView({ block: "nearest" });
  });
  if (signedIn && form) {
    loadTurnstile();
    const listed = form.querySelector("[data-listed]");
    const msg = form.querySelector("[data-ask-msg]");
    form.addEventListener("submit", async e => {
      e.preventDefault();
      const btn = form.querySelector("[type=submit]");
      btn.disabled = true; msg.hidden = true;
      try {
        const r = await api("/games/requests", { method: "POST", body: { name: form.name.value.trim(), exe_or_link: form.exe_or_link.value.trim(), note: form.note.value.trim(), turnstile: turnstileToken(form) } });
        if (r.already_listed) showOk(msg, "That game is already on the list.");
        else if (r.already_requested) showOk(msg, "That's already on the request list. We've noted another report.");
        else { showOk(msg, "Thanks — we've got your request."); form.exe_or_link.value = ""; form.note.value = ""; }
      } catch (x) { formErr(msg, x); }
      finally { btn.disabled = false; turnstileReset(); }
    });
  }
};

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
    const board = box.closest("section.card");
    if (rows.length < 5) { if (board) board.hidden = true; return; }
    if (board) board.hidden = false;
    box.innerHTML = `<table class="ct"><thead><tr><th class="rk">#</th><th>Player</th><th>Top game</th><th class="n">Hours · past 7 days</th></tr></thead><tbody>
      ${rows.map((r, i) => `<tr><td class="rk">${String(i + 1).padStart(2, "0")}</td><td><a href="/u/${encodeURIComponent(r.handle)}">${esc(r.display_name || r.handle)}</a></td><td>${esc(r.top_game || "—")}</td><td class="n">${h1(r.tenths)}</td></tr>`).join("")}
      </tbody></table>`;
  } catch (e) { box.innerHTML = `<p class="alert err" style="margin:18px">${esc(e.message)}</p>`; }
};


let gpResize = null;
/* Staff-verified tick: the same mark and wording as the desktop app. */
const VTICK_TIP = "Fraglink has verified this game's details and confirmed that playtime tracking works.";
const VTICK = `<i class="vtick" title="${VTICK_TIP.replace("'", "&#39;")}" aria-label="${VTICK_TIP.replace("'", "&#39;")}" role="img"><svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path fill="#3b82f6" d="M8 0l1.9 1.4 2.3-.2.8 2.2 2 1.2-.6 2.3.6 2.3-2 1.2-.8 2.2-2.3-.2L8 16l-1.9-1.4-2.3.2-.8-2.2-2-1.2.6-2.3L1 6.8l2-1.2.8-2.2 2.3.2z"/><path fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M5 8.2l2 2 4-4.2"/></svg></i>`;
/* ---------- game page: "Your activity" (signed in only) ---------- */
const clock = iso => new Intl.DateTimeFormat("en-AU", { hour: "numeric", minute: "2-digit", hour12: true, timeZone: ZONE }).format(new Date(iso));
/* "21 Dec", with the year once it is not this one. */
const actDate = iso => (dayKey(iso).slice(0, 4) === dayKey(Date.now()).slice(0, 4) ? dateFmt : fullDate).format(new Date(iso));
function yourActivityHtml(name, a) {
  if (!a.played) {
    return `<section class="ya-none" aria-label="Your activity"><div><b>You haven't tracked ${esc(name)} yet</b><p>Launch the game with the Fraglink desktop app running to record your sessions here.</p></div>${a.app_linked ? "" : `<a class="btn pri" href="/download">Download Fraglink</a>`}</section>`;
  }
  const wow = a.game_id === "wow" || a.game_id === "wow_forever";
  const week = weekHours(a);
  const stat = (v, l) => `<div><b>${v}</b><span>${l}</span></div>`;
  const sessions = (a.recent || []).length ? `<div><div class="ya-h">Recent sessions</div><ul class="ya-sess">${a.recent.map(r => `<li><span class="d">${actDate(r.started_at)} · ${clock(r.started_at)}</span><span class="h">${durShort(r.duration_s)}</span></li>`).join("")}</ul></div>` : "";
  const friends = (a.friends || []).length ? `<div class="ya-fr"><div class="ya-h" title="Only friends whose game history is visible to you are shown.">Friends who play</div>${a.friends.map(f => {
    const nm = f.display_name || f.handle, href = "/u/" + encodeURIComponent(f.handle);
    return `<div class="fr"><a href="${href}" tabindex="-1" aria-hidden="true">${friendListAvatar(f.avatar, 28, f.handle, nm)}</a><a href="${href}">${esc(nm)}</a><span class="hrs">${totalLabel(f.total_min)}</span></div>`;
  }).join("")}</div>` : "";
  return `<section class="panel ya" aria-label="Your activity">
    <h2><span class="tab">Your activity</span><a class="more gp-allnews" href="/u/${encodeURIComponent(a.handle)}/activity">View my activity →</a></h2>
    <div class="body">
      <div class="ya-stats">
        ${stat(totalLabel(a.total_min), wow ? "Your playtime (incl. /played)" : "Your playtime")}
        ${stat(week === "–" ? "0 h" : week, "Past 7 days")}
        ${stat(a.last_played_at ? actDate(a.last_played_at) : "–", "Last played")}
        ${stat(a.last_session_s ? durShort(a.last_session_s) : "–", "Last session")}
      </div>
      ${sessions || friends ? `<div class="ya-cols">${sessions}${friends}</div>` : ""}
      ${wow ? `<div class="ya-foot"><a href="/connect/wow${a.game_id === "wow_forever" ? "?version=forever" : ""}">Import WoW /played →</a><a href="/connect/battlenet">Linked characters →</a></div>` : ""}
    </div>
  </section>`;
}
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
  // the compact prompt takes the place of an empty community stats block
  const empty = $(".gp-stats-empty", root);
  if (!a.played && empty) empty.remove();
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
  const srcs = [];
  if (d.game_id) srcs.push("/api/v1/game-art/" + encodeURIComponent(d.game_id) + ".jpg");
  if (d.steam_appid) srcs.push("/api/v1/art/" + d.steam_appid + ".jpg");
  const letter = `<span class="g-letter">${initial(d.name)}</span>`;
  const art = srcs.length
    ? `<img src="${esc(srcs[0])}" alt="${esc(d.name)}" width="280" height="158" data-art-fallbacks="${esc(srcs.slice(1).join(" "))}">`
    : letter;
  const about = d.description
    ? `<p class="gp-about">${esc(d.description)}${d.description_source === "Wikipedia" && d.description_url ? ` <a class="gp-src" href="${esc(d.description_url)}" rel="noopener">From Wikipedia</a>` : ""}</p><button type="button" class="btn sm" data-gp-more hidden>Show more</button>`
    : "";
  const store = (d.store && d.store.url)
    ? `<p class="gp-store"><a class="btn" href="${esc(d.store.url)}" rel="noopener nofollow" target="_blank">${esc(d.store.label || "Official site")}</a></p>`
    : "";
  const gpTime = min => (min || 0) < 60 ? `${nf.format(Math.round(min || 0))} min` : `${hrsShort(min)} h`;
  let stats;
  if (d.stats_visible && d.stats) {
    const s = d.stats;
    const imported = !!(s.has_imported || s.total_minutes > s.tracked_minutes);
    const note = imported ? `Includes imported${s.tracked_minutes > 0 ? ` · ${gpTime(s.tracked_minutes)} tracked on Fraglink` : ""}` : "";
    stats = `<div class="stats gp-stats" aria-label="Game stats">
        <div><b>${gpTime(s.total_minutes)}</b><span>Community total</span>${note ? `<small class="gp-sup">${note}</small>` : ""}</div>
        <div><b>${nf.format(s.players_this_week || 0)}</b><span>Players</span><small class="gp-sup">Past 7 days</small></div>
        <div><b>${nf.format(s.sessions || 0)}</b><span>${s.sessions === 1 ? "Tracked session" : "Tracked sessions"}</span></div>
      </div>`;
  } else {
    stats = `<div class="gp-stats gp-stats-empty" aria-label="Game stats">
        <p class="gp-note">${(d.min_players || 1) <= 1 ? "Hours and player counts show up once someone plays this with Fraglink." : `Hours and player counts show up once ${nf.format(d.min_players)} people have played this with Fraglink.`}</p>
        ${token() && me() ? "" : `<a class="btn sm" href="/download">Get Fraglink</a>`}
      </div>`;
  }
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
        <h2><span class="tab">Latest news</span>${d.news_source && d.news_source.trim().toLowerCase() !== "news" ? `<span class="more">${esc(d.news_source)}</span>` : ""}<a class="more gp-allnews" href="/news">All news →</a></h2>
        <div class="body"><ul class="g-upd">${newsItems}</ul></div>
      </section>`
    : `<section class="panel">
        <h2><span class="tab">Latest news</span></h2>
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
  const done = r => { setSession(pageUser(r.user)); location.href = safeNext(qs("next")) || "/"; };
  f.addEventListener("submit", async e => {
    e.preventDefault(); err.hidden = true; const b = $("button", f); b.disabled = true;
    try {
      const r = await api("/auth/login", { method: "POST", body: { email: f.login.value.trim(), password: f.password.value, turnstile: turnstileToken(f) } });
      if (r.mfa_required) { ticket = r.mfa_token; f.hidden = true; mf.hidden = false; mf.code.focus(); return; }
      done(r);
    } catch (x) { formErr(err, x); b.disabled = false; turnstileReset(); }
  });
  mf.addEventListener("submit", async e => {
    e.preventDefault(); const me2 = $("#mfa-err"); me2.hidden = true; const b = $("button", mf); b.disabled = true;
    try { done(await api("/auth/mfa", { method: "POST", body: { mfa_token: ticket, code: mf.code.value.trim() } })); }
    catch (x) { formErr(me2, x); b.disabled = false; if (x.code === "mfa_expired") setTimeout(() => location.reload(), 2500); }
  });
};

pages.signup = () => {
  if (token() && me()) { location.replace("/"); return; }
  const blockUntil = Number(localStorage.getItem("fl_dob_block_until") || 0);
  if (blockUntil > Date.now()) {
    const f = $("#signup"), err = $("#err");
    if (f) f.hidden = true;
    formErr(err, new Error("Sorry, you aren't eligible to create a Fraglink account right now."));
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
    if (f.password.value !== f.password2.value) { formErr(err, new Error("The passwords don't match.")); return; }
    if (!f.dob_year.value || !f.dob_month.value || !f.dob_day.value) {
      formErr(err, new Error("Please enter your date of birth.")); return;
    }
    const birth_date = `${f.dob_year.value}-${f.dob_month.value}-${f.dob_day.value}`;
    const b = $("button", f); b.disabled = true;
    try {
      const r = await api("/auth/signup", { method: "POST", body: { email: f.email.value.trim(), handle: f.handle.value.trim(), password: f.password.value, birth_date, turnstile: turnstileToken(f) } });
      setSession(pageUser(r.user));
      location.href = "/u/" + encodeURIComponent(r.user.handle) + "?welcome=1" + (r.user.email ? "&sent=1" : "");
    } catch (x) {
      if (x.code === "too_young") {
        localStorage.setItem("fl_dob_block_until", String(Date.now() + 24 * 3600 * 1000));
        f.hidden = true;
      }
      formErr(err, x); b.disabled = false; turnstileReset();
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
    } catch (x) { formErr(err, x); turnstileReset(); }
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
    } catch (x) { formErr(err, x); }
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
    if (f.password.value !== f.password2.value) return formErr(err, new Error("The passwords don't match."));
    b.disabled = true;
    try {
      await api("/auth/reset", { method: "POST", body: { token: t, password: f.password.value } });
      // this browser's own sign-in: only the server can drop its cookie
      if (token()) await api("/auth/logout", { method: "POST", keepSession: true }).catch(() => {});
      clearSession(); f.reset();
      finish(true, "Your password has been changed.", "You've been signed out everywhere else, including the app. Sign in with your new password.",
        `<a class="btn dl" href="/login">Sign in</a>`);
    } catch (x) {
      if (x.code === "bad_token") deadLink("That reset link has expired or was already used.");
      else { formErr(err, x.status >= 500 ? new Error("Something went wrong on our side and your password wasn't changed. Please try again in a minute.") : x); b.disabled = false; }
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
      const u = me(); if (u) setSession(Object.assign(u, { email_verified: true }));
      $$(".verify-bar:not(.delete-bar)").forEach(el => el.remove());
      sessionStorage.removeItem("fl_vb_closed");
    }
    else showErr(m, new Error("This link was for an email address that's no longer on the account."));
  } catch (x) { showErr(m, x); }
};

/* ----- profile ----- */
const GPAGE = 15;
// The Games table in the wide-screen Overview shows fewer rows; phones and the Games tab use GPAGE.
const RETRO_GPAGE = 10;
function crestSvg(kind, emblem, i) {
  const id = "cg" + i;
  const pal = { gold: ["#f6d98a", "#c9962f", "#7a5410"], silver: ["#eef2f6", "#9aa7b5", "#4d5866"], platinum: ["#eef2f6", "#9aa7b5", "#4d5866"], bronze: ["#e0b07a", "#b87333", "#6a3e14"], orange: ["#f7c27a", "#d9822b", "#7a4310"], ruby: ["#f0a0a8", "#b4233a", "#5c101c"], cobalt: ["#9ec4f0", "#3d6ea8", "#1a3358"] };
  const [a, b, c] = pal[kind] || pal.gold;
  const marks = {
    B: `<text x="24" y="33" text-anchor="middle" font-size="16" font-weight="800" fill="#2a1a06" font-family="Space Grotesk,sans-serif">B</text>`,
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
  const subPath = bits[1] || "";
  const PROFILE_SUBS = ["games", "activity", "friends", "media", "milestones", "wow"];
  const wowAll = bits.length === 2 && bits[1] === "wow";
  const wowDeep = bits.length === 4 && bits[1] === "wow" && ["retail", "forever"].includes(bits[2]);
  const msPage = bits.length === 2 && bits[1] === "milestones";
  const subPage = bits.length === 2 && PROFILE_SUBS.includes(subPath);
  if (!handle) { location.replace(me() ? "/u/" + encodeURIComponent(me().handle) : "/login"); return; }
  if (bits.length > 1 && !wowAll && !wowDeep && !msPage && !subPage) { root.innerHTML = retroOnWide(`<div class="wrap-auth panel"><h2>${htab("Not found")}</h2><div class="body"><p>That page isn't on Fraglink.</p></div></div>`); return; }
  document.title = handle + " · Fraglink";
  let p;
  // The week's games don't depend on the profile answer, so ask for both at once. They are
  // optional: a failure means an empty list, never a rejected promise.
  const weekReq = api(profileWeekPath(handle), { keepSession: true })
    .then(wr => (wr && wr.games) || [], () => []);
  try { p = await api(profilePath(handle), { keepSession: true }); }
  catch (e) {
    if (e.status === 401) {
      root.innerHTML = retroOnWide(`<div class="narrow panel"><h2>${htab(esc(handle))}</h2><div class="body"><p>This profile is only visible to signed-in Fraglink players.</p><p><a class="btn" href="/login?next=${encodeURIComponent(location.pathname)}">Sign in</a> <a class="btn dl" href="/signup">Create an account</a></p></div></div>`);
      return;
    }
    root.innerHTML = retroOnWide(e.status === 404
      ? `<div class="narrow panel"><h2>${htab("Not found")}</h2><div class="body"><p>There's no Fraglink player called <b>${esc(handle)}</b>.</p></div></div>`
      : `<div class="narrow alert err">${esc(e.message)}</div>`);
    return;
  }
  const weekGames = await weekReq;
  // old username (renamed by staff): show the new address
  if (p.handle && p.handle.toLowerCase() !== String(handle).toLowerCase()) history.replaceState(null, "", "/u/" + encodeURIComponent(p.handle) + (wowDeep ? "/wow/" + bits[2] + "/" + encodeURIComponent(bits[3]) : subPage ? "/" + subPath : "") + location.search + location.hash);
  if (p.private) {
    const nm = esc(p.display_name || p.handle), next = encodeURIComponent(location.pathname + location.search);
    // Friend actions: hidden for yourself, friends and test accounts (server says can_add).
    let act = "";
    if (p.relation === "outgoing") act = `<span class="muted" style="margin-right:8px">Request sent</span><button class="btn sm" type="button" data-cancel-req>Cancel</button>`;
    else if (p.relation === "incoming") act = `<button class="btn dl" type="button" data-accept>Accept friend request</button>`;
    else if (p.can_add) act = !token() ? `<a class="btn blue" href="/login?next=${next}">Sign in to add ${nm}</a>` : `<button class="btn blue" type="button" data-add>+ Add friend</button>`;
    else if (!token()) act = `<a class="btn" href="/login?next=${next}">Sign in</a>`;
    root.innerHTML = `<div class="retro"><div class="narrow panel"><h2>${htab(nm)}</h2><div class="body" style="display:flex;gap:16px;align-items:center">${avatar(p.avatar, 64)}<div><p>This profile is private. Only ${nm}'s friends can see it.</p>
      <div class="pact">${act}</div><div class="alert err" data-perr hidden style="margin-top:8px"></div></div></div></div></div>`;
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
  const wowCard = (c, showRealm = true, compact = false) => {
    const col = WOW.color(c.class), cls = WOW.cls(c.class);
    const tick = c.verified ? `<span class="wc-tick" title="On the linked Battle.net account" aria-label="Verified on the linked Battle.net account">✓</span>` : "";
    const guild = c.show_guild && c.guild ? `<div class="wc-g">${wowGuildText(c.guild, wowGuildArmory(c))}</div>` : "";
    const faction = String(c.faction || "").toUpperCase(), facName = faction === "HORDE" ? "Horde" : faction === "ALLIANCE" ? "Alliance" : "";
    const fac = facName ? `<span class="wc-fac wc-fac-${facName.toLowerCase()}">${factionCrest(c.faction)}${facName}</span>` : "";
    const realmName = wowRealm(c);
    const realm = showRealm && realmName ? `<span class="wc-realm" title="${esc(realmName)}">${esc(realmName)}</span>` : "";
    const pvp = c.pvp || c.is_pvp ? `<span class="pv">PvP</span>` : "";
    const foot = fac || realm ? `<div class="wc-foot">${fac}${realm}</div>` : "";
    const ini = esc(String(c.name || "?").slice(0, 2));
    const lvl = Number(c.level) > 0 ? `Level ${c.level}` : "";
    const line = [lvl && `<span class="wc-lv">${esc(lvl)}</span>`, cls && `<span class="wc-cl">${esc(cls)}</span>`].filter(Boolean).join(" ");
    const open = poppable(c);
    if (compact) {
      return `<div class="wc wc-compact${open ? " wc-click" : ""}" style="--cls:${col}"${open ? ` data-wcid="${esc(c.id)}" tabindex="0" role="button" aria-label="Open ${esc(c.name)} character details"` : ""}><div class="wc-p"><span class="wc-ini">${ini}</span>${WOWAV.image(c, 'class="r" loading="lazy"')}${tick}</div><div class="wc-t"><div class="wc-n">${esc(c.name)}</div>${realmName ? `<div class="wc-realm">${esc(realmName)}</div>` : ""}<div class="wc-meta">${line}</div>${fac ? `<div class="wc-foot">${fac}</div>` : ""}${guild}</div>${pvp}</div>`;
    }
    return `<div class="wc${open ? " wc-click" : ""}" style="--cls:${col}"${open ? ` data-wcid="${esc(c.id)}" tabindex="0" role="button" aria-label="Open ${esc(c.name)} character details"` : ""}><div class="wc-p"><span class="wc-ini">${ini}</span>${WOWAV.image(c, 'class="r" loading="lazy"')}${tick}</div><div class="wc-t"><div class="wc-n">${esc(c.name)}</div>${line ? `<div class="wc-meta">${line}</div>` : ""}${guild}${foot}</div>${pvp}</div>`;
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
    box.innerHTML = rows.slice(0, wowPreviewCap()).map(c => wowCard(c, true, true)).join("") || `<p class="empty" style="padding:8px 0">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`;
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
  const overviewMobile = () => matchMedia("(max-width:768px)").matches;
  const wowPreviewCap = () => overviewMobile() ? 3 : 6;
  // Overview on a wider screen is the retro lower profile; every other view is the live one.
  const retroView = () => (subPath === "" && !overviewMobile());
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
    if (!p.milestones) {
      root.innerHTML = `<div class="wrap"><p>This player isn't sharing milestones.</p><p><a href="/u/${encodeURIComponent(p.handle)}">Back to profile</a></p></div>`;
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
    const card = (it, i) => `<article class="ms-card ${it.earned ? "ms-card--earned" : "locked"}${it.closest ? " closest" : ""}" style="--tier:${({bronze:"#D4976A",silver:"#BAC5D1",gold:"#E7BC54",plat:"#D8E4F0",platinum:"#D8E4F0",cobalt:"#729FE8",ruby:"#E97091"}[(it.tier || "").toLowerCase()] || "#BAC5D1")}"><div class="msi">${msCrest(it, i)}</div><div><span class="ms-tier ${esc((it.tier || "").toLowerCase())}">${esc(it.tier || "")}</span><b>${esc(it.title)}</b><small>${esc(it.line || "")}</small><em>${it.earned ? earnedLine(it) : `Locked · ${esc(it.detail || "")}`}</em>${it.earned ? "" : `<div class="pbar"><i style="width:${it.progress || 0}%"></i></div>`}</div></article>`;
    const paint = () => {
      const cat = root.dataset.cat || "all", st = root.dataset.st || "all";
      const rows = catalog.filter(it => (cat === "all" || it.category === cat) && (st === "all" || (st === "earned" ? it.earned : !it.earned)));
      const box = $("[data-mscat]", root);
      if (box) {
        if (!rows.length) box.innerHTML = `<p class="empty">No milestones match this filter.</p>`;
        else if (st === "all") {
          const earnedRows = rows.filter(it => it.earned);
          const lockedRows = rows.filter(it => !it.earned).sort((a, b) => (b.closest ? 1 : 0) - (a.closest ? 1 : 0));
          box.innerHTML = `${earnedRows.length ? `<h2 class="ms-sec">Earned</h2><div class="ms-cat">${earnedRows.map(card).join("")}</div>` : ""}${lockedRows.length ? `<h2 class="ms-sec">Locked · next up</h2><div class="ms-cat">${lockedRows.map(card).join("")}</div>` : ""}`;
        } else box.innerHTML = `<div class="ms-cat">${rows.map(card).join("")}</div>`;
      }
      $$("[data-cat]", root).forEach(b => b.classList.toggle("on", b.dataset.cat === cat));
      $$("[data-st]", root).forEach(b => b.classList.toggle("on", b.dataset.st === st));
      const sel = $("[data-cat-sel]", root); if (sel && sel.value !== cat) sel.value = cat;
    };
    root.innerHTML = `<div class="wrap ms-page"><a class="ms-back" href="/u/${encodeURIComponent(p.handle)}">« Back to profile</a>
      <section class="ms-hero"${bg ? ` style="background-image:url(${bg})"` : ""}><div class="in"><h1>${esc(p.display_name || p.handle)} · Milestones</h1>
      <div>${earned} / ${total} milestones earned (${pct}%)</div><div class="bar"><i style="width:${pct}%"></i></div>
      <div class="ms-stats"><div><b>${earned}</b><span>EARNED</span></div><div><b>${total - earned}</b><span>LOCKED</span></div><div><b>${closest ? closest.progress : 0}%</b><span>CLOSEST %</span></div></div></div></section>
      <div class="ms-filters"><div class="ms-filter-group ms-cat-d"><span class="ms-filter-label">Category</span>${cats.map(([id, label, n]) => `<button type="button" data-cat="${id}">${label} ${n}</button>`).join("")}</div>
      <label class="ms-cat-m"><span class="ms-filter-label">Category</span><select data-cat-sel aria-label="Category">${cats.map(([id, label, n]) => `<option value="${id}">${label} ${n}</option>`).join("")}</select></label>
      <div class="ms-filter-group ms-st"><span class="ms-filter-label">Status</span><button type="button" data-st="all">All</button><button type="button" data-st="earned">Earned</button><button type="button" data-st="locked">Locked</button></div></div>
      <div data-mscat></div></div>`;
    root.dataset.cat = "all"; root.dataset.st = "all";
    paint();
    root.addEventListener("click", e => {
      const c = e.target.closest("[data-cat]"), s = e.target.closest("[data-st]");
      if (c) { root.dataset.cat = c.dataset.cat; paint(); }
      if (s) { root.dataset.st = s.dataset.st; paint(); }
    });
    const catSel = $("[data-cat-sel]", root);
    if (catSel) catSel.addEventListener("change", () => { root.dataset.cat = catSel.value; paint(); });
    return;
  }
  if (wowAll) {
    document.title = "WoW characters · " + (p.display_name || p.handle);
    if (wowShow === "none" || wowOpen === "none") {
      root.innerHTML = retroOnWide(`<div class="wrap wow-page"><a href="/u/${encodeURIComponent(p.handle)}">← ${esc(p.display_name || p.handle)}</a><h1>WoW characters</h1><p class="empty">No WoW characters on this profile.</p>${manage ? `<p class="wow-foot">${manage}</p>` : ""}</div>`);
      return;
    }
    const paint = flav => { const box = $("[data-wowgal]", root); if (box) box.innerHTML = groupWowRealms(wowRows(flav)).map(g => `<section class="wow-realm"><h2>${esc(g.realm)}${g.showRegion ? ` <span class="sub">${esc(g.region)}</span>` : ""}<span class="wow-realm-count" aria-label="${g.rows.length} characters">${g.rows.length}</span></h2><div class="wow-gal">${g.rows.map(c => wowCard(c, false)).join("")}</div></section>`).join("") || `<p class="empty">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`; $$("[data-flav]", root).forEach(b => b.setAttribute("aria-pressed", b.dataset.flav === flav ? "true" : "false")); WOWAV.fill(root, p.handle); };
    const tog = wowToggle ? `<div class="seg" role="tablist" aria-label="Which roster to show"><button type="button" data-flav="wow" aria-pressed="${wowOpen === "wow"}">Retail</button><button type="button" data-flav="wow_forever" aria-pressed="${wowOpen === "wow_forever"}">Forever</button></div>` : "";
    root.innerHTML = `<div class="retro"><div class="wrap wow-page"><a class="wow-back" href="/u/${encodeURIComponent(p.handle)}">← ${esc(p.display_name || p.handle)}</a><div class="bar"><h1>WoW characters</h1>${tog}</div><div class="wow-realms" data-wowgal></div>${manage ? `<p class="wow-foot">${manage}</p>` : ""}</div></div>`;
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
  const self = p.relation === "self";
  let shownPres = pres; // follows the header's status line, so a redraw doesn't bring back the load-time game
  const owner = token();
  let page = null; // this draw of the profile, once it is on screen
  const played = playedTracker(p.handle, pres,
    () => !!page && page.isConnected && token() === owner && location.pathname.toLowerCase().startsWith("/u/" + p.handle.toLowerCase()),
    () => syncPlayedCells(root, shownPres, played));
  const listedGames = (p.games || []).filter(g => g.listed !== false);
  const main = listedGames[0];
  const banner = profileBanner(p.handle, pres, main);
  const total = p.overall ? p.overall.total_min : 0;

  let actions = "";
  if (p.relation === "none") actions = `<button class="btn pri" data-add>Add friend</button> <button class="btn" type="button" data-share>Share</button>`;
  else if (p.relation === "outgoing") actions = `<span class="btn" aria-disabled="true">Request sent</span> <button class="btn" type="button" data-share>Share</button>`;
  else if (p.relation === "incoming") actions = `<button class="btn pri" data-accept>Accept</button> <button class="btn" type="button" data-share>Share</button>`;
  else if (self) actions = `<a class="btn" href="/settings">Edit profile</a> <button class="btn" type="button" data-share>Share</button>`;
  else if (p.relation === "friend") actions = `<span class="btn" aria-disabled="true">Friends</span> <button class="btn" type="button" data-share>Share</button>`;
  else if (p.relation === "public" && !token()) actions = `<a class="btn pri" href="/login?next=${encodeURIComponent(location.pathname)}">Add friend</a> <button class="btn" type="button" data-share>Share</button>`;

  const hero = heroStatus(pres), line = hero.line;
  let sub = pres ? `<span class="status hero-status" title="${esc(line.title)}">${presenceMark(line, pres)}${line.html}</span>` : "";
  if (p.friend_count != null) sub += (sub ? " · " : "") + `${p.friend_count} friend${p.friend_count === 1 ? "" : "s"}`;
  const badges = (p.linked || []).filter(l => BRAND[l.provider]).length ? `<div class="lbadges">${p.linked.filter(l => BRAND[l.provider]).map(l => {
    const [nm, col, path] = BRAND[l.provider], tip = esc(nm + (l.display ? ": " + l.display : " (verified)"));
    const inner = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${path}"/></svg><i class="vt" aria-hidden="true">✓</i>`;
    return l.url ? `<a class="lb" href="${esc(l.url)}" target="_blank" rel="noopener" style="--bc:${col}" data-tip="${tip}" aria-label="${tip}">${inner}</a>` : `<span class="lb" tabindex="0" style="--bc:${col}" data-tip="${tip}" aria-label="${tip}">${inner}</span>`;
  }).join("")}</div>` : "";
  const np = "";
  const sec = (title, body, right, cls, id) => `<section class="card sx${cls ? " " + cls : ""}"${id ? ` id="${id}"` : ""}><div class="ch"><h2>${title}</h2>${right ? `<span class="more">${right}</span>` : ""}</div>${body}</section>`;
  // Reporting lives behind "···": only signed in, on someone else's profile.
  const pmore = !self && token() ? `<span class="pmore"><button type="button" class="btn pmore-btn" aria-haspopup="menu" aria-expanded="false" aria-label="More profile actions">&#8943;</button><div class="pmore-menu" role="menu" aria-label="Profile actions" hidden><button type="button" role="menuitem" tabindex="-1" data-report-profile>Report profile</button>${p.avatar && p.avatar.kind === "upload" ? `<button type="button" role="menuitem" tabindex="-1" data-report>Report profile picture</button>` : ""}</div></span>` : "";
  const kpi = `<div class="kpi">${p.history_visible ? `<div><b>${total > 0 && total < 60 ? "&lt;1" : nf.format(Math.round(total / 60))}</b><span>Total hours</span></div><div${p.overall.week_label ? ` title="Tracked hours, ${esc(p.overall.week_label)}"` : ""}><b>${p.overall.tenths_7d != null ? (p.overall.tenths_7d / 10).toFixed(1) : hrsShort(p.overall.minutes_7d)}</b><span>Past 7 days</span></div>` : ""}${self || Array.isArray(p.friends) ? `<a href="${self ? "/friends" : "#friends"}" class="kf"><b>${p.friend_count}</b><span>Friends</span></a>` : `<div><b>${p.friend_count}</b><span>Friends</span></div>`}</div>`;
  const nick = p.display_name || p.handle, prevs = (p.previous_names || []).filter(n => n.toLowerCase() !== nick.toLowerCase() && n.toLowerCase() !== p.handle.toLowerCase());
  const loc = p.location || p.country ? [p.location ? esc(p.location) : esc(countryName(p.country)), flag(p.country)].filter(Boolean).join(" ") : "";
  const links = connIconsHtml(p.linked);
  const compactHead = !!subPath;
  const head = `<section class="pbanner${compactHead ? " pbanner-sub" : ""}"><div class="art" style="background-image:url(${banner.url()})"></div><div class="fd"></div><div class="grain"></div>
    <div class="wrap"><div class="pid">
      <div class="av big">${avatar(p.avatar, 132)}</div>
      <div class="pinfo"><h1><span class="pname"${prevs.length ? ` tabindex="0" data-tip="${esc("Previously known as: " + prevs.join(", "))}"` : ""}>${esc(p.display_name || p.handle)}</span> <small>@${esc(p.handle)}</small></h1>
        <div class="${hero.cls}" title="${esc(hero.title)}">${hero.html}</div>
        <div class="meta">${[p.member_since ? "Member since " + fullDate.format(new Date(p.member_since)) : "", p.friend_count != null ? p.friend_count + " friend" + (p.friend_count === 1 ? "" : "s") : ""].filter(Boolean).join(" · ")}</div>
        ${links}
      </div>
      <div class="pright"><div class="pacts">${actions}${pmore}</div>
        <div class="pstats">${p.history_visible ? `<div><b>${total > 0 && total < 60 ? "&lt;1" : nf.format(Math.round(total / 60))}<small class="hrs-suf">hrs</small></b><span>Total hours</span></div><div><b>${p.overall.tenths_7d != null ? (p.overall.tenths_7d / 10).toFixed(1) : hrsShort(p.overall.minutes_7d)}</b><span>Past 7 days</span></div>` : ""}<div><b>${nf.format(p.games_total || (p.games || []).length)}</b><span>Games</span></div></div>
      </div>
    </div>
    <div class="stabs-wrap"><nav class="stabs" aria-label="Profile sections">
      <a href="/u/${encodeURIComponent(p.handle)}" class="${!subPath ? "on" : ""}" data-ptab="overview">Overview</a>
      <a href="/u/${encodeURIComponent(p.handle)}/games" class="${subPath === "games" ? "on" : ""}" data-ptab="games">Games</a>
      ${p.milestones ? `<a href="/u/${encodeURIComponent(p.handle)}/milestones" class="${subPath === "milestones" ? "on" : ""}" data-ptab="milestones">Milestones</a>` : ""}
      <a href="/u/${encodeURIComponent(p.handle)}/activity" class="${subPath === "activity" ? "on" : ""}" data-ptab="activity">Activity</a>
      <a href="/u/${encodeURIComponent(p.handle)}/friends" class="${subPath === "friends" ? "on" : ""}" data-ptab="friends">Friends</a>
      <a href="/u/${encodeURIComponent(p.handle)}/media" class="${subPath === "media" ? "on" : ""}" data-ptab="media">Media</a>
    </nav></div></div></section>`;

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
        <div class="mpcodes">${codes.map(([l, v]) => `<div class="code"><b>${l}</b><input class="t" readonly value="${esc(v)}"><button class="btn sm" type="button" data-copy="${esc(v)}">Copy</button></div>`).join("")}</div></div>`, `<a href="/media">Media &amp; signatures »</a>`)
    : sec("Miniprofile", `<div class="body mp mpv"><a href="/u/${encodeURIComponent(p.handle)}" title="${esc(p.display_name || p.handle)} on Fraglink">${sigPreview(p.handle)}</a></div>`, `<a href="/media">Media &amp; signatures »</a>`);

  // Details: two-column grid. Status and friend count already live in the banner.
  const kv = (k, v) => v ? `<dt>${k}</dt><dd>${v}</dd>` : "";
  const regionVal = p.gaming_region ? esc(p.gaming_region) : (p.country ? `${esc(countryName(p.country))} ${flag(p.country)}` : "");
  const gpItems = [["Genres", p.favorite_genres ? esc(p.favorite_genres) : ""], ["Usually on", p.usually_on ? esc(p.usually_on) : ""], ["Voice chat", p.voice_chat ? esc(p.voice_chat) : ""], ["Region", regionVal]].filter(([, v]) => v);
  const gpref = gpItems.length
    ? `<div class="gpref"><h3>Gaming preferences</h3><div class="gpref-grid">${gpItems.map(([k, v]) => `<dl class="kv"><dt>${k}</dt><dd>${v}</dd></dl>`).join("")}</div></div>`
    : self ? `<div class="gpref"><h3>Gaming preferences</h3><p class="gpref-empty">Add your gaming preferences in Settings</p></div>` : "";
  const details = sec("About " + esc(nick), `${p.about ? `<p class="bio">${esc(p.about)}</p>` : ""}<dl class="kv">
      ${p.age != null ? `<div><dt>Age</dt><dd>${esc(String(p.age))}</dd></div>` : ""}
      ${p.gaming_style ? `<div><dt>Style</dt><dd>${esc(p.gaming_style)}</dd></div>` : ""}
      ${main ? `<div><dt>Main game</dt><dd>${gameLink(main.game_id, main.name)}</dd></div>` : ""}
      ${loc ? `<div><dt>Location</dt><dd>${loc}</dd></div>` : ""}
    </dl><div class="details-grid" hidden>
      <dl class="kv">${kv("Name", `${esc(nick)}${nick !== p.handle ? ` <span class="mut">(${esc(p.handle)})</span>` : ""}`)}${kv("Location", loc)}${kv("Age", p.age != null ? String(p.age) : "")}${kv("Gender", p.gender ? esc(p.gender) : "")}${kv("Real name", p.real_name ? esc(p.real_name) : "")}</dl>
      <dl class="kv">${kv("Style", p.gaming_style ? esc(p.gaming_style) : "")}${main ? kv("Main game", gameLink(main.game_id, main.name)) : ""}${kv("Member since", p.member_since ? fullDate.format(new Date(p.member_since)) : "")}</dl>
    </div>`, "", "about");
  const gprefCard = gpItems.length
    ? sec("Gaming preferences", `<dl class="kv">${gpItems.map(([k, v]) => `<div><dt>${k}</dt><dd>${v}</dd></div>`).join("")}</dl><div class="gpref" hidden><div class="gpref-grid">${gpItems.map(([k, v]) => `<dl class="kv"><dt>${k}</dt><dd>${v}</dd></dl>`).join("")}</div></div>`, "", "gprefs")
    : self ? sec("Gaming preferences", `<div class="body"><p class="gpref-empty">Add your gaming preferences in Settings</p></div>`, "", "gprefs") : "";
  let games, gamesRow, gamesArgs, gamesBody;
  if (!p.history_visible && !p.games_visible) {
    const why = p.relation === "friend" || p.relation === "public" ? `${esc(p.handle)} keeps their play history private.` : `Add ${esc(p.handle)} as a friend to see their games and hours.`;
    gamesArgs = [`<div class="body empty">${why}</div>`];
  } else if (!p.games || !p.games.length) {
    gamesArgs = [`<div class="body empty">No hours recorded yet.${self ? ` <a href="/download">Get the app</a> and play something.` : ""}</div>`, "", "", "games"];
  } else {
    const w7 = x => x.tenths_7d != null ? (x.tenths_7d > 0 ? h1(x.tenths_7d) : "-") : hours(x.minutes_7d);
    const row = g => `<tr><td><span class="gico">${g.listed === false && !self ? icon("manual:unlisted", g.name) : iconLink(g.game_id, g.name)}</span>${g.listed === false && !self ? `<span class="empty">${esc(g.name)}</span>` : gameLink(g.game_id, g.name)}${g.tier && g.tier !== "tracked" && g.tier !== "imported" ? ` <span class="tier">${esc(g.tier)}</span>` : ""}</td>
      <td class="n">${w7(g)}</td><td class="n">${hours(g.total_min)}</td><td class="n hide-sm" data-played="${esc(g.game_id)}" data-at="${esc(g.last_played_at || "")}">${lastPlayedHtml(shownPres, g.game_id, played.at(g.game_id, g.last_played_at))}</td></tr>`;
    // One page of the table at a given page size. The profile answer holds GPAGE rows, enough for either.
    gamesBody = per => `
      <div class="gtb">${searchBox("Search games", "gq")}<span class="seg" role="tablist" aria-label="Which games to show"><button type="button" class="btn sm on" data-gf="all">All games</button><button type="button" class="btn sm" data-gf="week">Played in the past 7 days</button></span><span class="mut" data-gcount>${p.games_total} game${p.games_total === 1 ? "" : "s"} shown</span></div>
      <table class="gt" style="width:100%;border-collapse:collapse"><thead><tr>${[["name", "Game", ""], ["week", "Past 7 days", "n"], ["total", "Total", "n"], ["recent", "Last played", "n hide-sm"]].map(([k, l, c]) => `<th class="${c} srt${k === "total" ? " on" : ""}" data-gs="${k}" tabindex="0" role="button" aria-sort="${k === "total" ? "descending" : "none"}" title="Sort by ${l.toLowerCase()}">${l}<i>${k === "total" ? " ▾" : ""}</i></th>`).join("")}</tr></thead>
      <tbody data-gbody>${p.games.slice(0, per).map(row).join("")}</tbody>
      <tfoot><tr class="tot"><td>Overall hours</td><td class="n">${w7(p.overall)}</td><td class="n">${hours(p.overall.total_min)}</td><td class="hide-sm"></td></tr></tfoot></table>
      <div data-gpager>${(p.games_total || p.games.length) > per ? pagerHtml(0, per, p.games_total) : ""}</div>`;
    gamesArgs = [gamesBody(GPAGE), "", "", "games"];
    gamesRow = row;
  }
  games = sec("Games", ...gamesArgs);
  let topGames = [], topMax = 1;
  const mpRow = (g, i, week, mx = week ? Math.max(1, ...topGames.map(x => x.tenths_7d || 0)) : topMax) => {
    const at = played.at(g.game_id, g.last_played_at), data = `data-last="${esc(g.game_id)}" data-at="${esc(g.last_played_at || "")}"`;
    return `<tr class="mp-row"><td class="rk">${String(i + 1).padStart(2, "0")}</td><td class="g">${g.listed === false && !self ? icon("manual:unlisted", g.name) : iconLink(g.game_id, g.name)}${g.listed === false && !self ? esc(g.name) : gameLink(g.game_id, g.name)}<span class="mp-sub" ${data} data-total="${g.total_min || 0}" data-week="${week ? 1 : 0}">${mpSub({ ...g, last_played_at: at }, week)}</span></td><td class="bar"><div class="hb"><i class="${i ? "" : "top"}" style="width:${Math.max(3, Math.round(((week ? g.tenths_7d : g.total_min) || 0) / mx * 100))}%"></i></div></td><td class="n mp-week${weekHours(g) === "–" ? " dim" : ""}">${tableValue(weekHours(g))}</td><td class="n mp-tot">${tableValue(totalLabel(g.total_min))}</td><td class="n mp-last" ${data}>${tableValue(at ? lastPlayed(at) : "–")}</td></tr>`;
  };
  const mostPlayedCard = () => {
    topGames = (p.games || []).slice(0, 10);
    topMax = Math.max(1, ...topGames.map(g => g.total_min || 0));
    return (!p.history_visible && !p.games_visible) || !topGames.length ? games : sec("Most played", `<table class="gt mp-table">
      <thead><tr><th class="rk">#</th><th>Game</th><th class="bar">Relative activity</th><th class="n mp-week">Past 7 days</th><th class="n">Total</th><th class="n">Last played</th></tr></thead>
      <tbody>${topGames.map((g, i) => mpRow(g, i, false)).join("")}</tbody>
      <tfoot><tr><td colspan="3">${(p.games_total || topGames.length) === 1 ? "Across 1 game" : "Across all " + nf.format(p.games_total || topGames.length) + " games"}</td><td class="n mp-week">${p.overall && p.overall.tenths_7d != null ? h1(p.overall.tenths_7d) : ""}</td><td class="n">${totalLabel(p.overall && p.overall.total_min)}</td><td></td></tr></tfoot>
    </table>`, `<div class="mp-head"><div class="seg mp-seg"><button type="button" class="on" data-mp="all">All time</button><button type="button" data-mp="week">Past 7 days</button></div><a class="more" href="/u/${encodeURIComponent(p.handle)}/games">All ${nf.format(p.games_total || topGames.length)} games →</a></div>`, "mp");
  };

  // Public cards: name, guild, class, avatar, verified tick. No hours and no past names.
  let wowc = "";
  const WC = (p.wow_characters || []).filter(c => !c.hidden);
  if (wowShow !== "none" && WC.length) {
    const ordered = flav => wowRows(flav).slice().sort((a, b) => (a.featured || 9) - (b.featured || 9));
    const nWow = WC.length;
    const grid = flav => { const rows = ordered(flav); return `<div class="wcs" data-wowcards>${rows.slice(0, wowPreviewCap()).map(c => wowCard(c, true, true)).join("") || `<p class="empty" style="padding:8px 0">No ${flav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`}</div>`; };
    const tog = wowToggle ? `<div class="seg" role="tablist" aria-label="Which roster to show"><button type="button" data-wflav="wow" aria-pressed="${wowOpen === "wow"}">Retail</button><button type="button" data-wflav="wow_forever" aria-pressed="${wowOpen === "wow_forever"}">Forever</button></div>` : "";
    const wowHead = `<div class="wow-head">${tog}${self ? ` <a class="wow-manage" href="/settings#wow">Manage</a>` : ""} <a class="wow-all" href="/u/${encodeURIComponent(p.handle)}/wow">View all ${nWow} →</a></div>`;
    wowc = sec("WoW characters", grid(wowOpen), wowHead, "wow");
  }

  // Milestones: real join date, hours, library and streaks from the server.
  let ach = "";
  const M = p.milestones;
  if (M && Array.isArray(M.items) && M.items.length) {
    const total = M.total || 46, earned = M.earned || M.items.length, pct = total ? Math.round(earned * 100 / total) : 0;
    const href = `/u/${encodeURIComponent(p.handle)}/milestones`;
    const next = (M.catalog || []).find(x => x.closest) || (typeof M.closest === "object" ? M.closest : (M.catalog || []).find(x => x.key === M.closest));
    ach = sec("Milestones", `<div class="msbar"><i style="width:${pct}%"></i></div><div class="msgrid">${M.items.slice(0, 6).map((it, i) => `<div class="ms${i > 2 ? " ms-desk" : ""}">${geoEmblem(it.tier)}<div class="mt"><span class="tier ${esc((it.tier || "").toLowerCase())}">${esc(it.tier || "")}</span><b>${esc(it.title)}</b><span>${esc(it.line || it.detail || "")}</span></div></div>`).join("")}</div>${next ? `<div class="nextms"><span>Next up</span><b>${esc(next.title || "")}</b><span class="num">${esc(next.line || next.detail || "")}</span><div class="hb"><i style="width:${next.progress || 0}%"></i></div><span class="num">${next.progress || 0}%</span></div>` : `<div class="ms-sum"><div class="ms-sum-l">${earned} of ${total} milestones earned<div class="bar"><i style="width:${pct}%"></i></div></div><a href="${href}">All milestones →</a></div>`}<a class="ms-all-m" href="${href}">All milestones →</a>`, `<span class="sub2"><b class="num">${earned}</b> of ${total} earned</span><a href="${href}">All milestones →</a>`, "mssc");
  }

  // Mini activity: last 3 days, events + per-game daily totals
  const items = [];
  (p.events || []).forEach(e => {
    const at = new Date(e.at);
    if (e.kind === "friend") items.push({ at, html: `<span class="ev">&#128101;</span><span><b>${esc(p.display_name || p.handle)}</b> is now friends with <a href="/u/${encodeURIComponent(e.handle)}">${esc(e.display_name || e.handle)}</a></span>` });
    if (e.kind === "first_play") { const g = e.name ? { game_id: e.game_id, name: e.name } : null; if (g) items.push({ at, html: `${iconLink(g.game_id, g.name)}<span>Played <b>${isUnlisted(g.game_id) ? "a game" : gameLink(g.game_id, g.name)}</b></span>` }); }
  });
  const daysM = new Map();
  if (p.history_visible) (p.recent || []).forEach(r => {
    const d = new Date(r.ended_at), k = dayKey(d);
    if (!daysM.has(k)) daysM.set(k, { at: d, games: new Map() });
    const g = daysM.get(k).games, gk = r.game_id + "|" + r.game_name, cur = g.get(gk) || { id: r.game_id, name: r.game_name, secs: 0, at: d };
    cur.secs += r.duration_s || 0; if (d > cur.at) cur.at = d; g.set(gk, cur);
  });
  daysM.forEach(d => d.games.forEach(g => items.push({ at: g.at, html: `${iconLink(g.id, g.name)}<span>Played <b>${isUnlisted(g.id) ? "a game" : gameLink(g.id, g.name)}</b></span><span class="t num">${durShort(g.secs)}</span>` })));
  items.sort((x, y) => y.at - x.at);
  const actCap = () => 6;
  const activityRows = () => {
    let html = nowRowHtml(shownPres, false);
    let lastDay = "";
    items.forEach(it => {
      const lbl = dayLabel(it.at);
      html += (lbl !== lastDay ? `<div class="day ma-day">${lbl}</div>` : "") + `<div class="ai ma-row">${it.html}</div>`;
      lastDay = lbl;
    });
    return html;
  };
  const actEmpty = `<span class="empty">${p.history_visible ? "Nothing in the last few days." : "Activity is visible to friends when shared."}</span>`;
  const miniCard = () => sec("Recent activity", `<div class="act mact" data-cap="${actCap()}">${activityRows() || actEmpty}</div>`, `<a data-actlink href="/u/${encodeURIComponent(p.handle)}/activity">See more →</a>`, "activity");
  const activityPane = () => sec("Recent activity", `<div class="act mact">${activityRows() || actEmpty}</div>`, "", "activity");

  const friendLine = f => {
    const name = f.display_name || f.handle;
    const href = "/u/" + encodeURIComponent(f.handle);
    const d = friendDescription(f);
    const fp = friendPresence(f);
    const cls = d.offline ? "off" : fp.active && fp.p.game_name ? "ingame" : fp.state;
    const badge = f.avatar ? friendListAvatar(f.avatar, 36, f.handle, name) : '<span class="fav c' + ((name.length % 4) + 1) + '">' + esc((name || "?").slice(0, 1).toUpperCase()) + "</span>";
    return '<div class="fr pfr" data-fh="' + esc(f.handle) + '"><a class="fp-avatar" href="' + href + '">' + badge + friendDot(f, true) + '</a><a href="' + href + '">' + esc(name) + '</a><span class="st ' + cls + ' fp-phone" title="' + esc(d.title) + '">' + d.html + "</span></div>";
  };
  const friendCap = () => overviewMobile() ? 5 : 8;
  const friendBody = list => `<div data-profile-friends>${list.length ? list.map(friendLine).join("") : `<div class="body"><span class="empty">No friends yet.</span></div>`}</div>`;
  const friendHead = self ? `<a href="/friends">See all friends</a>` : `${p.friend_count}`;
  const friendsCard = () => Array.isArray(p.friends) ? sec("Friends", friendBody(p.friends.slice(0, friendCap())), friendHead, "", "friends") : "";
  const frFull = Array.isArray(p.friends) ? sec("Friends", friendBody(p.friends), friendHead, "", "friends") : "";
  const rig = p.rig ? sec("Gaming rig", `<dl class="rig2">${RIG_FIELDS.filter(([k]) => p.rig[k]).map(([k, l]) => `<div><dt>${l}</dt><dd>${esc(p.rig[k])}</dd></div>`).join("")}</dl>`, self ? `<a href="/settings#rig">Edit</a>` : "")
    : self ? sec("Gaming rig", `<div class="body empty">Show off your setup. <a href="/settings#rig">Add your gaming rig</a>.</div>`) : "";
  wireWowPop();
  root.addEventListener("click", e => {
    const b = e.target.closest("[data-wflav]"); if (!b || !wowToggle) return;
    $$("[data-wflav]", root).forEach(x => x.setAttribute("aria-pressed", x === b ? "true" : "false"));
    const box = $("[data-wowcards]", root); if (!box) return;
    const rows = wowRows(b.dataset.wflav).slice().sort((a, c) => (a.featured || 9) - (c.featured || 9));
    box.innerHTML = rows.slice(0, wowPreviewCap()).map(c => wowCard(c, true, true)).join("") || `<p class="empty" style="padding:8px 0">No ${b.dataset.wflav === "wow_forever" ? "Forever" : "Retail"} characters.</p>`;
    WOWAV.fill(box, p.handle);
  });
  const days = weekDays(p);
  const weekCard = p.history_visible ? sec("Past 7 days", `<div class="weekbars"><div class="bars">${barsHtml(days, 48)}</div><div class="dl7">${days.map(d => `<span class="${dayStamp(d) ? "today" : ""}">${d.dow}</span>`).join("")}</div></div>`, `<span class="sub2">${esc((p.overall && p.overall.week_label) || "")} · <b class="num">${p.overall && p.overall.tenths_7d != null ? h1(p.overall.tenths_7d) : ""}</b></span>`, "week") : "";
  const pane = ["games", "activity", "friends", "media"].includes(subPath) ? subPath : "overview";
/* retro:start */
  /* A live section inside the retro layout: styled by the live CSS, not retro.css (css_scope.py). */
  const liveIn = html => html ? `<div class="live-in">${html}</div>` : "";
  /* The lower half on wider screens: the retro panels, in the retro order. */
  let retroFriendRows = null;
  const retroLower = () => {
    const sec = (title, body, right, cls, id) => `<section class="panel sx${cls ? " " + cls : ""}"${id ? ` id="${id}"` : ""}><h2>${htab(title, right ? `<span class="more">${right}</span>` : "")}</h2>${body}</section>`;
    const miniprofile = !p.public_profile
      ? (self ? sec("Miniprofile", `<div class="body empty">Your profile is private (friends only), so there's no public link or signature image. <a href="/settings#privacy">Privacy settings</a></div>`) : "")
      : self ? sec("Miniprofile", `<div class="body mp">${sigPreview(p.handle)}
          <div class="mpt">Embed this anywhere (forums, blogs, Discord). It updates live.</div>
          <div class="mpcodes">${codes.map(([l, v]) => `<div class="code"><b>${l}</b><input class="t" readonly value="${esc(v)}"><button class="btn sm" type="button" data-copy="${esc(v)}">Copy</button></div>`).join("")}</div>
          <div class="mpt"><a href="/media">Media &amp; signatures »</a></div></div>`, `<a href="/media">Media &amp; signatures »</a>`, "", "media")
      : sec("Miniprofile", `<div class="body mp mpv"><a href="/u/${encodeURIComponent(p.handle)}" title="${esc(p.display_name || p.handle)} on Fraglink">${sigPreview(p.handle)}</a><div class="mpt"><a href="/media">Media &amp; signatures »</a></div></div>`, `<a href="/media">Media &amp; signatures »</a>`, "", "media");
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
      </div></div>${p.about ? `<div class="about"><h3>About me</h3><p>${esc(p.about)}</p></div>` : ""}`);
    const prefsPanel = gpItems.length
      ? sec("Gaming preferences", `<dl class="kv gpref-side">${gpItems.map(([k, v]) => `<div><dt>${k}</dt><dd>${v}</dd></div>`).join("")}</dl>`, "", "gprefs")
      : self ? sec("Gaming preferences", `<div class="body"><p class="gpref-empty">Add your gaming preferences in Settings</p></div>`, "", "gprefs") : "";
    const gamesPanel = liveIn(mostPlayedCard());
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
    let act = nowRowHtml(shownPres, true);
    let lastDay = "";
    items.forEach(it => {
      const lbl = dayLabel(it.at);
      act += (lbl !== lastDay ? `<div class="ma-day">${lbl}</div>` : "") + `<div class="ma-row">${it.html}</div>`;
      lastDay = lbl;
    });
    const moreAct = `<div class="seemore"><a href="#" data-actmore>See more »</a></div>`;
    const mini = sec("Recent activity", `<div class="body mact" data-cap="${ACT_CAP}">${act || `<span class="empty">${p.history_visible ? "Nothing in the last few days." : "Activity is visible to friends when shared."}</span>`}${moreAct}</div>`, "", "", "activity");

    const friendStatus = f => {
      const d = friendDescription(f);
      const { active } = friendPresence(f);
      if (d.offline) return '<div class="fstate off fp-text" title="' + esc(d.title) + '">' + d.html + "</div>";
      if (active && f.game_name) return '<div class="gm-st fp-text">' + d.html + "</div>";
      const listen = listenOf(f);
      if (listen) return '<div class="gm-st listen" role="img" aria-label="' + esc("Listening to " + listen) + '" title="' + esc(listen) + '">' + spotifyIco() + '<span class="gn">' + esc(listen) + "</span></div>";
      const cls = f.status === "online" ? "on" : f.status === "away" ? "away" : "off";
      return '<div class="fstate ' + cls + '">' + d.html + "</div>";
    };
    /* The server sends every friend: show 12, the rest on request. */
    const FRIEND_CAP = 12;
    retroFriendRows = list => list.map((f, i) => '<div class="fi" data-fh="' + esc(f.handle) + '"' + (i >= FRIEND_CAP ? " data-extra hidden" : "") + '><a class="fp-avatar" href="/u/' + encodeURIComponent(f.handle) + '">' + friendListAvatar(f.avatar, 32, f.handle, f.display_name || f.handle) + friendDot(f, true) + '</a><div class="who"><a class="nm" href="/u/' + encodeURIComponent(f.handle) + '">' + esc(f.display_name || f.handle) + "</a>" + friendStatus(f) + "</div></div>").join("");
    const fr = Array.isArray(p.friends) ? sec("Friends", `<div class="body">${p.friends.length ? `<div class="flist">${p.friends.map((f, i) => `<div class="fi" data-fh="${esc(f.handle)}"${i >= FRIEND_CAP ? " data-extra hidden" : ""}><a class="fp-avatar" href="/u/${encodeURIComponent(f.handle)}">${friendListAvatar(f.avatar, 32, f.handle, f.display_name || f.handle)}${friendDot(f, true)}</a><div class="who"><a class="nm" href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a>${friendStatus(f)}</div></div>`).join("")}</div>${p.friends.length > FRIEND_CAP ? `<div class="seemore"><a href="#" data-frmore>Show all ${p.friends.length} »</a></div>` : ""}` : `<span class="empty">No friends yet.</span>`}</div>`, self ? `<a href="/friends">See all friends</a>` : `${p.friend_count}`, "", "friends") : "";
    const rig = p.rig ? sec("Gaming rig", `<div class="body"><dl class="rig">${RIG_FIELDS.filter(([k]) => p.rig[k]).map(([k, l]) => `<dt>${l}</dt><dd>${esc(p.rig[k])}</dd>`).join("")}</dl></div>`, self ? `<a href="/settings#rig">Edit</a>` : "")
      : self ? sec("Gaming rig", `<div class="body empty">Show off your setup. <a href="/settings#rig">Add your gaming rig</a>.</div>`) : "";
    return `<div class="retro r-profile"><div class="wrap"><div class="pv3"><div class="g2v"><div class="col">${details}${gamesPanel}${liveIn(weekCard)}${liveIn(wowc)}${liveIn(ach)}${miniprofile}</div><aside class="col">${prefsPanel}${liveIn(miniCard())}${rig}${fr}</aside></div></div></div></div>`;
  };
  const wireRetroLower = () => {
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
      actMore.dataset.open = open ? "0" : "1";
      actMore.textContent = open ? "See more »" : "Show less";
      capActivity(box);
    });
  };
/* retro:end */
  const liveLower = (actFull = activityPane()) => `<main class="wrap pbody" data-ptabs>
    <div class="col-main" data-pane="overview"${pane !== "overview" ? " hidden" : ""}>${mostPlayedCard()}${weekCard}${wowc}${ach}</div>
    <aside class="col-side" data-pane="overview"${pane !== "overview" ? " hidden" : ""}>${details}${gprefCard}${miniCard()}${friendsCard()}</aside>
    <div class="col-main" data-pane="games"${pane !== "games" ? " hidden" : ""}>${games}</div>
    <div class="col-main" data-pane="milestones" hidden>${ach}</div>
    <div class="col-main" data-pane="activity"${pane !== "activity" ? " hidden" : ""}>${actFull}</div>
    <div class="col-main" data-pane="friends"${pane !== "friends" ? " hidden" : ""}>${frFull}</div>
    <div class="col-main" data-pane="media"${pane !== "media" ? " hidden" : ""}>${pane === "media" ? miniprofile : ""}</div>
  </main>${rig && pane === "overview" ? `<section class="wrap rigbar card" data-rig>${rig}</section>` : ""}`;
  root.innerHTML = `<div class="profile">` + head + `<div class="wrap">${pendingDelete}${welcome}</div><div class="p-lower" data-lower></div></div>`;
  const drawLower = () => {
  $("[data-lower]", root).innerHTML = retroView() ? retroLower() : liveLower();
  if (retroView()) wireRetroLower();
  $$(".mact", root).forEach(capActivity);
  syncPlayedCells(root, shownPres, played); // the live layout's tables were built at load
  $$("[data-mp]", root).forEach(b => b.addEventListener("click", () => {
    $$("[data-mp]", root).forEach(x => x.classList.toggle("on", x === b));
    const week = b.dataset.mp === "week";
    const src = week && weekGames.length ? weekGames : (p.games || []);
    const rows = src.slice().sort((a, c) => week ? ((c.tenths_7d || 0) - (a.tenths_7d || 0) || (c.total_min || 0) - (a.total_min || 0)) : ((c.total_min || 0) - (a.total_min || 0))).slice(0, 10);
    const mx = Math.max(1, ...rows.map(g => week ? (g.tenths_7d || 0) : (g.total_min || 0)));
    const tb = root.querySelector("[data-lower] table.mp-table tbody");
    if (!tb) return;
    tb.innerHTML = rows.map((g, i) => mpRow(g, i, week, mx)).join("");
    const table = tb.closest("table"); if (table) table.dataset.mpMode = week ? "week" : "all";
  }));
  WOWAV.fill(root, p.handle);
  const gbody = $("[data-gbody]", root), gpg = $("[data-gpager]", root);
  if (gbody && gpg) {
    // Sorted and paged on the server. Clicking the active column flips its direction; another
    // column starts in its natural one (Game A→Z, the numbers biggest first, Last played newest).
    const st = { offset: 0, sort: "total", dir: "desc", q: "", filter: "all" };
    let asked = 0;
    const per = retroView() ? RETRO_GPAGE : GPAGE; // matches the table just drawn
    const load = async keepPos => {
      const n = ++asked;
      const qs = new URLSearchParams({ show: "games", limit: per, offset: st.offset, sort: st.sort, dir: st.dir, tz: TZ });
      if (st.q) qs.set("q", st.q);
      if (st.filter === "week") qs.set("filter", "week");
      gbody.style.opacity = .5;
      try {
        const r = await api("/users/" + encodeURIComponent(p.handle) + "/profile?" + qs, { keepSession: true });
        await loadIcons(r.games.map(g => g.game_id));
        if (n !== asked || !gbody.isConnected) return;
        // A pager clicked while the list was changing can point past the end: show the last page.
        if (!r.games.length && r.total && st.offset >= r.total) { st.offset = Math.floor((r.total - 1) / per) * per; return load(keepPos); }
        gbody.innerHTML = r.games.map(gamesRow).join("") || `<tr><td colspan="4" class="empty">No games match.</td></tr>`;
        gpg.innerHTML = r.total > per ? pagerHtml(st.offset, per, r.total, st.q) : "";
        const gc = $("[data-gcount]", root); if (gc) gc.textContent = `${r.total} game${r.total === 1 ? "" : "s"} shown`;
        if (keepPos) { const t = gbody.closest("section"); if (t.getBoundingClientRect().top < 0) t.scrollIntoView({ block: "start" }); }
      } catch (x) { if (n !== asked) return; gpg.textContent = x.message; }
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
  $$("[data-copy]", root).forEach(b => b.addEventListener("click", () => { navigator.clipboard && navigator.clipboard.writeText(b.dataset.copy); b.textContent = "Copied"; setTimeout(() => b.textContent = "Copy", 1500); }));
  const rigBox = $("[data-rig]", root);
  if (rigBox && matchMedia("(max-width:768px)").matches) {
    rigBox.classList.add("rig-collapse");
    const head = $(".ch", rigBox);
    if (head) head.addEventListener("click", () => rigBox.classList.toggle("open"));
  }
  };
  drawLower();
  // The friends socket triggers a fresh, privacy-filtered profile read. Poll too, for signed-out
  // visitors and for profile friends who aren't friends of the viewer.
  if (Array.isArray(p.friends)) {
    const viewerToken = token();
    let busy = false, again = false, debounce = null, stopped = false, heardFirst = false;
    const lower = $("[data-lower]", root);
    const here = () => !stopped && lower && lower.isConnected && token() === viewerToken;
    let unhear = () => {};
    const stop = () => {
      stopped = true;
      clearTimeout(debounce);
      clearInterval(poll);
      unhear();
      document.removeEventListener("visibilitychange", visible);
    };
    const paint = next => {
      if (!Array.isArray(next.friends)) {
        p.friends = null;
        $$("#friends", lower).forEach(el => el.remove());
        stop();
        return;
      }
      const list = next.friends;
      if (presenceSig(p.friends) === presenceSig(list) && p.friend_count === next.friend_count) return;
      p.friends = list;
      if (next.friend_count != null) p.friend_count = next.friend_count;
      $$("#friends", lower).forEach(panel => {
        if (!self) {
          const more = $(":scope > h2 .more, :scope > .ch .more", panel);
          if (more) more.textContent = String(p.friend_count != null ? p.friend_count : list.length);
        }
        if (retroView() && retroFriendRows) {
          const body = $(":scope > .body", panel);
          if (!body) return;
          if (!list.length) { body.innerHTML = '<span class="empty">No friends yet.</span>'; return; }
          let box = $(".flist", body);
          if (!box) { body.innerHTML = '<div class="flist"></div>'; box = $(".flist", body); }
          const expanded = $$("[data-extra]", box).some(el => !el.hidden);
          patchFriendRows(box, retroFriendRows(list));
          if (expanded) $$("[data-extra]", box).forEach(el => { el.hidden = false; });
          const more = $("[data-frmore]", body);
          if (list.length <= 12 || expanded) {
            if (more) more.parentNode.remove();
          } else if (more) {
            more.textContent = "Show all " + list.length + " »";
          } else {
            body.insertAdjacentHTML("beforeend", '<div class="seemore"><a href="#" data-frmore>Show all ' + list.length + " »</a></div>");
            const link = $("[data-frmore]", body);
            link.addEventListener("click", e => {
              e.preventDefault();
              $$("[data-extra]", body).forEach(el => { el.hidden = false; });
              link.parentNode.remove();
            });
          }
        } else {
          const box = $("[data-profile-friends]", panel);
          if (!box) return;
          const shown = pane === "friends" ? list : list.slice(0, friendCap());
          if (!shown.length) box.innerHTML = '<div class="body"><span class="empty">No friends yet.</span></div>';
          else if (box.querySelector(".pfr") || !box.children.length) patchFriendRows(box, shown.map(friendLine).join(""));
          else box.innerHTML = shown.map(friendLine).join("");
        }
      });
    };
    const schedule = () => { clearTimeout(debounce); debounce = setTimeout(refresh, 250); };
    async function refresh() {
      if (!here()) { stop(); return; }
      if (document.visibilityState !== "visible") return;
      if (busy) { again = true; return; }
      busy = true;
      try {
        const next = await api("/users/" + encodeURIComponent(handle) + "/profile?limit=1&tz=" + encodeURIComponent(TZ), { keepSession: true });
        if (!here()) return;
        const ids = (next.friends || []).map(f => f.game_id).filter(Boolean);
        if (ids.length) await Promise.race([loadIcons(ids), new Promise(r => setTimeout(r, STATUS_ICON_MS))]);
        if (here()) paint(next);
      } catch (e) {
        if (here() && (e.status === 401 || e.status === 403 || e.status === 404)) {
          $$("#friends", lower).forEach(el => el.remove());
          p.friends = null;
          stop();
        }
      } finally {
        busy = false;
        if (again && !stopped) { again = false; schedule(); }
      }
    }
    function visible() { if (document.visibilityState === "visible") schedule(); }
    unhear = onFriendsLive(liveData => {
      if (!here()) { stop(); return; }
      if (!heardFirst) {
        heardFirst = true;
        const mine = (liveData.list && liveData.list.friends) || [];
        const differs = mine.some(f => {
          const cur = (p.friends || []).find(x => String(x.handle).toLowerCase() === String(f.handle).toLowerCase());
          const now = f.presence || {};
          return cur && (cur.status !== now.status || (cur.game_id || null) !== (now.game_id || null));
        });
        if (!differs) return;
      }
      schedule();
    });
    const poll = setInterval(refresh, 30000);
    document.addEventListener("visibilitychange", visible);
  }

  banner.attach($(".pbanner .art", root));
  page = $(".pbanner", root);
  startIntro(root, "profile:" + p.handle.toLowerCase(), ".pstats > div:not(:last-child) > b");
  syncPulse(root);
  const noActivity = p.history_visible ? "Nothing in the last few days." : "Activity is visible to friends when shared.";
  watchProfileStatus(root, p, next => {
    shownPres = next;
    played.see(next);
    banner.show(next);
    syncPlayedCells(root, next, played);
    syncNowRows(root, next, noActivity);
  });
  wireConnIcons(root);
  wireProfileMenu(root);
  const onTab = $(".stabs a.on", root);
  if (onTab && onTab.scrollIntoView) onTab.scrollIntoView({ inline: "center", block: "nearest" });
  if (wowc) pullFreshWowCards();
  // Crossing the phone breakpoint swaps Overview's lower half (and its caps); the top stays put.
  // The other tabs look the same at any width, and redrawing would drop their search, sort and page.
  let overviewWasMobile = overviewMobile();
  const onOverviewResize = () => {
    const mobile = overviewMobile();
    if (mobile === overviewWasMobile) return;
    overviewWasMobile = mobile;
    if (pane !== "overview" || !root.isConnected || !$("[data-lower]", root)) return;
    const flav = currentWowFlav(); // the redraw puts the default roster's button back
    drawLower();
    $$("[data-wflav]", root).forEach(x => x.setAttribute("aria-pressed", x.dataset.wflav === flav ? "true" : "false"));
    refreshVisibleWow();
  };
  if (root._overviewResize) removeEventListener("resize", root._overviewResize);
  root._overviewResize = onOverviewResize;
  addEventListener("resize", onOverviewResize);
  $$('a[href="#friends"]', root).forEach(a => a.addEventListener("click", e => { const f = $("#friends", root); if (!f) return; e.preventDefault(); f.scrollIntoView({ behavior: "smooth", block: "center" }); f.classList.add("flash"); setTimeout(() => f.classList.remove("flash"), 1200); }));
  const rp = $("[data-report-profile]", root);
  if (rp) rp.addEventListener("click", async e => {
    e.preventDefault(); const reason = prompt("Report this profile to the Fraglink moderators. What's wrong? (name, about text, impersonation...)"); if (reason === null) return;
    try { await api("/users/" + encodeURIComponent(p.handle) + "/report", { method: "POST", body: { reason } }); rp.textContent = "Reported. Thanks."; } catch (x) { alert(x.message); }
  });
  const add = $("[data-add]", root), acc = $("[data-accept]", root), more = $("[data-more]", root), rep = $("[data-report]", root);
  if (add) add.addEventListener("click", async () => { if (!token()) return requireLogin(); add.disabled = true; try { await api("/friends/request", { method: "POST", body: { handle: p.handle } }); add.textContent = "Friend request sent"; } catch (e) { add.disabled = false; alert(e.message); } });
  if (acc) acc.addEventListener("click", async () => { acc.disabled = true; try { await api("/friends/respond", { method: "POST", body: { handle: p.handle, accept: true } }); location.reload(); } catch (e) { acc.disabled = false; alert(e.message); } });
  if (rep) rep.addEventListener("click", async e => {
    e.preventDefault(); const reason = prompt("Report this picture to the Fraglink moderators. What's wrong with it? (optional)"); if (reason === null) return;
    try { await api("/users/" + encodeURIComponent(p.handle) + "/avatar/report", { method: "POST", body: { reason } }); rep.textContent = "Reported. Thanks."; } catch (x) { alert(x.message); }
  });
  const share = $("[data-share]", root);
  if (share) share.addEventListener("click", async e => {
    e.stopPropagation();
    let menu = $(".share-menu", root);
    if (menu) { menu.remove(); return; }
    menu = document.createElement("div");
    menu.className = "share-menu";
    menu.innerHTML = `<button type="button" data-share-copy>Copy profile link</button><a href="/u/${encodeURIComponent(p.handle)}/media">Share profile or get a signature</a>`;
    share.parentNode.appendChild(menu);
    growFrom(menu, share);
    const copy = $("[data-share-copy]", menu);
    if (copy) copy.addEventListener("click", async () => {
      const url = siteBase() + "/u/" + encodeURIComponent(p.handle);
      try { await navigator.clipboard.writeText(url); copy.textContent = "Link copied"; } catch (x) {}
    });
    const close = ev => { if (!menu.contains(ev.target) && ev.target !== share) { menu.remove(); document.removeEventListener("click", close); } };
    setTimeout(() => document.addEventListener("click", close), 0);
  });
};
/* The profile's "···" menu: arrows move, Enter/Space use an item (they are buttons), Escape
   closes and returns to "···", a click or tap anywhere else closes. */
function wireProfileMenu(root) {
  const wrap = $(".pmore", root);
  if (!wrap) return;
  const btn = $(".pmore-btn", wrap), menu = $(".pmore-menu", wrap), items = $$('[role="menuitem"]', menu);
  const outside = e => { if (!wrap.isConnected || !wrap.contains(e.target)) close(false); };
  const escape = e => { if (e.key === "Escape") { e.preventDefault(); close(true); } };
  const close = refocus => {
    menu.hidden = true;
    btn.setAttribute("aria-expanded", "false");
    document.removeEventListener("pointerdown", outside, true);
    document.removeEventListener("keydown", escape);
    if (refocus) btn.focus();
  };
  const open = at => {
    const share = $(".share-menu", root); if (share) share.remove();
    menu.hidden = false;
    growFrom(menu, btn);
    btn.setAttribute("aria-expanded", "true");
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape);
    if (at != null) items[at].focus();
  };
  // detail is 0 for a keyboard "click", which moves into the menu
  btn.addEventListener("click", e => { if (menu.hidden) open(e.detail === 0 ? 0 : null); else close(false); });
  btn.addEventListener("keydown", e => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault(); open(e.key === "ArrowDown" ? 0 : items.length - 1);
  });
  menu.addEventListener("keydown", e => {
    const at = items.indexOf(document.activeElement), n = items.length;
    const to = e.key === "ArrowDown" ? (at + 1) % n : e.key === "ArrowUp" ? (at - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1;
    if (to >= 0) { e.preventDefault(); items[to].focus(); }
    else if (e.key === "Tab") close(false);
  });
}
function rank(p) { return !p ? 0 : p.status === "online" ? (p.game_name ? 3 : 2) : p.status === "away" ? 1 : 0; }
function friendRow(f, opts) {
  const p = f.presence || {};
  const listen = p.status !== "offline" && !p.game_name ? listenText(p) : "";
  const st = p.status === "online" ? (p.game_name ? "playing" : "online") : p.status === "away" ? "away" : "offline";
  const labels = { playing: "Playing", online: "Online", away: "Away", offline: "Offline" };
  const stHtml = listen
    ? listenStatusHtml(listen)
    : '<span class="st fp-list-status ' + esc(p.status || "") + '">' + labels[st] + "</span>";
  const game = p.status !== "offline" && p.game_name ? `<div class="gm ingame">${iconLink(p.game_id, p.game_name)}${isUnlisted(p.game_id) ? "Playing a game" : gameLink(p.game_id, p.game_name)}</div>` : "";
  const custom = p.status !== "offline" && p.custom_status ? `<div class="gm">${esc(p.custom_status)}</div>` : "";
  return `<div class="fr" data-h="${esc(f.handle)}"><span class="fp-avatar">${friendListAvatar(f.avatar, 32, f.handle, f.display_name || f.handle)}${friendDot(f, true)}</span><div class="who">
    <div class="nm"><span><a href="/u/${encodeURIComponent(f.handle)}">${esc(f.display_name || f.handle)}</a>${f.display_name && f.display_name !== f.handle ? ` <small>${esc(f.handle)}</small>` : ""}</span>${stHtml}</div>${game}${custom}</div>
    ${opts && opts.actions ? `<div class="acts">${opts.actions}</div>` : ""}</div>`;
}

/* ----- friends ----- */
pages.friends = async () => {
  if (!requireLogin()) return;
  const root = $("#friends"), msg = $("#msg");
  const FP = 50, fs = { offset: 0, q: "", show: "all" };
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
      catch (x) { formErr(msg, x); }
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

/* ----- settings (tabs) ----- */
const RIG_FIELDS = [["manufacturer", "Manufacturer", "e.g. Custom build, Alienware"], ["cpu", "Processor", "e.g. Ryzen 7 7800X3D"], ["gpu", "Video card", "e.g. RTX 4070"], ["memory", "Memory", "e.g. 32 GB DDR5"], ["storage", "Storage", "e.g. 2 TB NVMe"], ["motherboard", "Motherboard", ""], ["monitor", "Monitor", "e.g. 27\" 1440p 165 Hz"], ["monitor2", "Second monitor", ""], ["headset", "Headset", ""], ["microphone", "Microphone", ""], ["keyboard", "Keyboard", ""], ["mouse", "Mouse", ""], ["mousepad", "Mouse pad", ""], ["controller", "Controller", ""], ["chair", "Chair", ""], ["case", "Case", ""], ["os", "Operating system", "e.g. Windows 11"], ["other", "Other", "Anything else in your setup"]];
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
  const keep = () => setSession(Object.assign(me() || {}, { id: u.id, handle: u.handle, display_name: u.display_name, email: u.email, avatar: u.avatar, email_verified: u.email_verified, mail_live: u.mail_live, staff_role: u.staff_role || null, timezone: u.timezone || null }));
  keep(); renderHeader(); verifyBar();
  const tabs = () => {
    const t = BASE_TABS.slice();
    if (u.has_wow) { const i = t.findIndex(x => x[0] === "games"); t.splice(i + 1, 0, ["wow", "World of Warcraft"]); }
    return t;
  };
  const tab = () => { const t = location.hash.replace("#", "").split("/")[0]; if (t === "gaming-preferences") return "account"; return tabs().some(x => x[0] === t) ? t : "account"; };
  const row = (label, html, hint) => `<label>${label}</label><div>${html}${hint ? `<div class="sub">${hint}</div>` : ""}</div>`;
  const msg = `<div class="alert" hidden data-msg></div>`;
  const activeSaves = new Map();
  const ok = (el, t) => {
    const m = $("[data-msg]", el);
    const save = el && (el._saveContext || (el.closest && el.closest("form") && el.closest("form")._saveContext));
    if (save) {
      save.result = "success";
      save.text = t;
      if (m) {
        if (t === "Saved.") { m.hidden = true; m.textContent = ""; }
        else { m.className = "save-note"; m.textContent = t; m.hidden = false; }
      }
      return;
    }
    if (t === "Saved.") {
      if (m) { m.className = "save-note"; m.textContent = "Saved"; m.hidden = false; }
      clearTimeout(m && m._saveTimer);
      if (m) m._saveTimer = setTimeout(() => { if (m.className === "save-note") m.hidden = true; }, 1500);
      return;
    }
    showSaved(m, t);
  }, bad = (el, e) => {
    const save = el && el._saveContext;
    if (save) {
      save.result = "error";
      showErr($("[data-msg]", el), e);
      return;
    }
    formErr($("[data-msg]", el), e);
  };
  const loadFail = (el, e) => showErr($("[data-msg]", el), e); // nothing was submitted: no shake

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
      ${row("Username", `<b>${esc(u.handle)}</b> <small style="color:#9A9CA0">playfraglink.com/u/${esc(u.handle)}</small>`, "Your sign-in name and profile address. It's permanent; ask staff if it really needs changing.")}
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
    let first; try { first = await api(`/me/games?limit=${PG}&tz=${encodeURIComponent(TZ)}`); } catch (e) { loadFail(el, e); return; }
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
        <span class="nm">${esc(x.name)}<small>${hours(x.total_min)} total · ${x.minutes_7d ? hours(x.minutes_7d) + " this week · " : ""}${lastPlayed(x.last_played_at)}</small></span>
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
    try { c = await api("/connect"); } catch (x) { return loadFail(box, x); }
    const card = (p, logo, blurb) => {
      const v = c[p] || {}, l = v.linked;
      if (!l && !v.off && !v.available) return ""; // not built yet: hide rather than show a "Coming soon" stub
      const right = l
        ? `${p === "steam" && v.import ? `<button class="btn sm" type="button" data-import>Import hours</button> ` : ""}${p === "bnet" && u.has_wow ? `<a class="btn sm" href="/settings#wow">Manage WoW</a> ` : ""}<button class="btn sm" type="button" data-unlink="${p}">Unlink</button>`
        : v.off ? `<span class="btn sm" aria-disabled="true">Turned off for now</span>` : v.available ? `<button class="btn sm blue" type="button" data-link="${p}">${p === "steam" ? "Sign in through Steam" : "Link " + NAMES[p]}</button>` : `<span class="btn sm" aria-disabled="true">Coming soon</span>`;
      const who = l ? `${p === "steam" ? `<a href="https://steamcommunity.com/profiles/${esc(l.uid)}" rel="noopener">${esc(l.display || l.uid)}</a>` : `<b>${esc(l.display || l.uid)}</b>`} ${l.verified ? `<span class="vbadge">✓ Verified</span>` : `<span class="sub">(not verified)</span>`}${l.last_sync_at ? `<div class="sub">Last imported ${fullDate.format(new Date(l.last_sync_at))}${l.sync_status === "private" ? " · Steam game details were private" : ""}</div>` : ""}${p === "bnet" ? (v.wow_imported_at ? `<div class="sub">Last imported ${fullDate.format(new Date(v.wow_imported_at))}</div>` : `<div class="sub"><a href="/connect/battlenet">No /played upload yet</a></div>`) : ""}`
        : `<span class="sub">${blurb}</span>`;
      return `<div class="conn"><span class="cl cl-${p}">${logo}</span><div class="conn-info"><b style="display:block">${NAMES[p]}</b>${who}</div><div class="conn-actions">${right}</div></div>`;
    };
    box.innerHTML = msg + `<div style="padding:0 14px">
      ${card("steam", `<img src="/assets/brand-steam.svg" alt="" width="22" height="22">`, c.steam && c.steam.import ? "Verify your Steam account and import your Steam hours." : "Verify your Steam account. It shows as a badge on your profile.")}
      ${card("discord", `<img src="/assets/brand-discord.svg" alt="" width="22" height="22">`, "Show your Discord name on your profile.")}
      ${card("bnet", `<img src="/assets/brand-battlenet.svg" alt="" width="22" height="22">`, "Show your BattleTag on your profile.")}
      ${c.bnet && c.bnet.needs_reconnect ? `<div class="conn-sub"><span class="sub warn">Reconnect Battle.net to verify characters.</span> ${u.has_wow ? `<a href="/settings#wow">Manage WoW</a>` : ""}</div>` : ""}
      <div class="conn conn-spotify-row"><span class="cl cl-spotify"><svg viewBox="0 0 24 24" width="28" height="28" aria-hidden="true"><path fill="#1ED760" d="${SPOTIFY_PATH}"/></svg></span><div class="conn-info"><b style="display:block">Spotify</b>
        <span class="sub">Link your Spotify profile. Listening status comes automatically from the desktop app, no Spotify login needed.</span>
        <form data-spotify class="conn-spotify">
          <label class="sp-url">Spotify profile URL<input class="t" name="url" maxlength="120" placeholder="Username or open.spotify.com/user/…" value="${esc((me() && me().spotify_url) || u.spotify_url || "")}"></label>
          <label class="sub"><input type="checkbox" name="show" ${u.show_spotify_status === false ? "" : "checked"}> Show listening status</label>
          <button class="btn sm pri" type="submit">Save Spotify</button>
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
      const btn = $$("button", sf).find(x => x.type === "submit");
      if (btn && btn._saveState && btn._saveState.busy) return;
      const state = btn ? saveButton(btn) : null;
      try {
        const r = await api("/me/spotify", { method: "POST", body: { url: sf.url.value, show_spotify_status: sf.show.checked } });
        if (me()) Object.assign(me(), { spotify_url: r.spotify_url, show_spotify_status: r.show_spotify_status });
        u.spotify_url = r.spotify_url; u.show_spotify_status = r.show_spotify_status;
        showSaveNote(box, r.spotify_url ? "Spotify profile saved." : "Spotify profile cleared.");
        if (state) state.success();
      } catch (x) {
        if (state) {
          state.error();
          const m = $("[data-msg]", box);
          if (m) showErr(m, x); else bad(box, x);
        } else bad(box, x);
      }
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
    let s; try { s = await api("/me/sessions"); } catch (e) { loadFail(box, e); return; }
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
  const submitSettings = async e => {
    const f = e.target.closest("form[data-f]"); if (!f) return; e.preventDefault();
    const k = f.dataset.f, v = n => f.elements[n] ? f.elements[n].value : undefined;
    try {
      if (k === "name") { const r = await api("/me/display_name", { method: "POST", body: { display_name: v("display_name") } }); u.display_name = r.display_name; keep(); renderHeader(); ok(f, r.changes_left == null ? "Saved." : `Saved. ${r.changes_left} more change${r.changes_left === 1 ? "" : "s"} today.`); }
      else if (k === "about" || k === "rig" || k === "gprefs") {
        const body = { about: k === "about" ? v("about") : u.about, location: k === "about" ? v("location") : u.location, gaming_style: (k === "about" ? v("gaming_style") : u.gaming_style) || null };
        // The server keeps the stored rig when none is sent, so only the rig form sends one.
        if (k === "rig") body.rig = Object.fromEntries(RIG_FIELDS.map(([n]) => [n, v(n)]));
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
      else if (k === "email") { await api("/me/email", { method: "POST", body: { current_password: v("current_password"), new_email: v("new_email").trim() } }); await refresh(); render(); f._saveContext.result = "success"; showSaveNote($("#pane"), "Email changed. We sent a link to confirm the new address. Can't find it? Check your junk or spam folder."); }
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
  };
  root.addEventListener("submit", async e => {
    const f = e.target.closest("form[data-f]"); if (!f) return;
    const k = f.dataset.f;
    if (!["name", "about", "rig", "gprefs", "tz", "email", "pw"].includes(k)) return submitSettings(e);
    e.preventDefault();
    if (activeSaves.has(k)) return;
    const buttons = $$("button", f);
    const btn = e.submitter || buttons.find(x => x.type === "submit");
    if (!btn) return submitSettings(e);
    const save = { result: "", text: "" };
    activeSaves.set(k, save);
    f._saveContext = save;
    const state = saveButton(btn);
    let finalButton = btn, finalState = state;
    try {
      await submitSettings(e);
    } finally {
      activeSaves.delete(k);
      delete f._saveContext;
      if (!btn.isConnected && save.result === "success") {
        const replacement = $$("form[data-f] button", root).find(x => x.closest("form").dataset.f === k && x.type === "submit");
        if (replacement) {
          finalButton = replacement;
          finalState = saveButton(replacement);
        }
        state.cancel();
      }
      if (save.result === "success") finalState.success();
      else if (save.result === "error") finalState.error();
      else finalState.cancel();
    }
  });

  root.addEventListener("change", async e => {
    const f = e.target.closest("form[data-f]");
    if (e.target.id === "av-file") {
      const file = e.target.files[0]; e.target.value = ""; if (!file) return; const pane = $("#pane");
      if (file.size > 2 * 1024 * 1024) return bad(pane, new Error("Images can be up to 2 MB."));
      cropEditor(file, async crop => {
        const q = `?x=${crop.x}&y=${crop.y}&size=${crop.size}`;
        const r = await fetch(API + "/me/avatar" + q, { method: "POST", credentials: "same-origin", headers: { "X-Fraglink-CSRF": "1", "Content-Type": "application/octet-stream" }, body: file });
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
      else if (b.matches("[data-resend]")) { e.preventDefault(); if (!u.mail_live) return; await api("/me/verify/resend", { method: "POST" }); showOk($("[data-msg]", pane), "Sent. Check your inbox. Can't find it? Check your junk or spam folder."); }
      else if (b.matches("[data-save-dob]")) {
        const day = $('[name=dob_day]', pane), month = $('[name=dob_month]', pane), year = $('[name=dob_year]', pane);
        if (!day.value || !month.value || !year.value) { alert("Please enter your date of birth."); return; }
        const birth_date = `${year.value}-${month.value}-${day.value}`;
        if (b._saveState && b._saveState.busy) return;
        let state = saveButton(b);
        try {
          const r = await api("/me/profile", { method: "POST", body: { birth_date } });
          Object.assign(u, r); if (r.details) u.details = r.details; keep(); render();
          const next = $("[data-save-dob]", root);
          if (!b.isConnected && next) { state.cancel(); state = saveButton(next); }
          state.success();
        } catch (x) { state.error(); alert(x.message); if (x.code === "account_paused") { clearSession(); location.href = "/login"; } }
      } else if (b.matches("[data-export]")) {
        const r = await fetch(API + "/export.zip?tz=" + encodeURIComponent(TZ), { credentials: "same-origin" });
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

/* Bars under the header: after the preview strip, or (legal pages have none) in its place. */
function addTopBar(el) {
  const flag = $(".preview-flag");
  if (flag) flag.after(el); else $("#rbars").append(el);
}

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
  addTopBar(d);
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
    addTopBar(d);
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
      if (p.slug !== slug) history.replaceState(null, "", p.url);
      root.className = "wrap-read";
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
    root.className = "wrap-ed";
    root.innerHTML = `<section class="head"><div><h1>News</h1><div class="sub">Updates from the Fraglink team.</div></div></section>
      <div class="panel"><div class="body nlist">${d.items.length ? d.items.map((n, i) => `<a class="nrow${n.image ? " has-img" : ""}" href="${esc(n.url)}">${n.image ? `<img ${newsSrc(n.image)} alt="" ${i ? 'loading="lazy"' : 'fetchpriority="high"'} width="220" height="124">` : ""}<div><small>${fullDate.format(new Date(n.at))}${n.pinned ? ' · <span class="pin">Pinned</span>' : ""}</small><b>${esc(cleanNewsTitle(n.title))}</b>${n.summary ? `<p>${esc(cleanSummary(n.summary))}</p>` : ""}</div></a>`).join("") : `<p class="empty">No news yet.</p>`}</div></div>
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
  window.FL = { api, esc, $, $$, hours, dur, since, fullDate, shortMonthFmt, token, me, showErr, showOk, icon, loadIcons, initial, API, cookieAuth: true };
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
  document.body.classList.toggle("signedin", !!token() && document.body.dataset.page === "home");
  document.body.classList.toggle("profile", document.body.dataset.page === "profile" || document.body.dataset.page === "u");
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

/* ---------- first data requests ---------- */
const homePath = () => "/home?tz=" + encodeURIComponent(TZ);
const profilePath = handle => "/users/" + encodeURIComponent(handle) + "/profile?limit=" + GPAGE + "&tz=" + encodeURIComponent(TZ);
const profileWeekPath = handle => "/users/" + encodeURIComponent(handle) + "/profile?show=games&sort=week&limit=10&tz=" + encodeURIComponent(TZ);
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
    if (handle && !["milestones", "wow"].includes(bits[2])) start(profileWeekPath(handle), { keepSession: true });
  }
})();

/* ---------- boot ---------- */
document.addEventListener("DOMContentLoaded", async () => {
  await Promise.all([featuresReady, sessionReady]);
  // the account didn't arrive with the session: one more try, before anything is drawn without it
  if (token() && !me() && document.body.dataset.page !== "settings" && document.body.dataset.page !== "verify") await api("/me").then(m => setSession(pageUser(m.user))).catch(() => {});
  renderHeader();
  if (!applyFeatures()) return;
  const year = new Date().getFullYear();
  $$("#year, [data-year]").forEach(y => { y.textContent = year; });
  banner();
  const f = pages[document.body.dataset.page];
  // Submit buttons in the page HTML start disabled (data-wait) until the page's handlers exist.
  const ready = () => $$("button[data-wait]").forEach(b => { b.disabled = false; b.removeAttribute("data-wait"); });
  if (f) Promise.resolve(f()).catch(e => { console.error(e); }).finally(ready); else ready();
  verifyBar();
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
  if (qs("deleted")) { const d = new Date(qs("deleted")); const el = document.createElement("div"); el.className = "verify-bar delete-bar"; el.innerHTML = `<div class="wrap">Your account is scheduled for deletion${isNaN(d) ? "" : " on " + fullDate.format(d)}. Sign in again before then to keep it.</div>`; addTopBar(el); }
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
      if (im) { const r = await fetch(`${API}/users/${encodeURIComponent(handle)}/wow/${encodeURIComponent(c.id)}/render.png`, { credentials: "same-origin" });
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

/* Homepage "Click to expand": show the full app screenshot in a dialog on top of the page.
   Without JS the link still opens the image itself. */
(() => {
  const links = Array.from(document.querySelectorAll("a.appshot[data-shotbox]"));
  const link = links[0];
  if (!link || typeof HTMLDialogElement !== "function" || !HTMLDialogElement.prototype.showModal) return;
  let box = null, trigger = null;
  const build = () => {
    box = document.createElement("dialog");
    box.className = "shotbox";
    box.setAttribute("aria-label", "Fraglink app screenshot");
    box.innerHTML = `<button type="button" class="shotbox-x" aria-label="Close screenshot"><svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></svg></button><img src="${link.getAttribute("href")}" width="969" height="1122" alt="The Fraglink tray app showing friends online and what they are playing" decoding="async">`;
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
  links.forEach(shot => shot.addEventListener("click", e => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    if (!box) build();
    if (box.open) return;
    trigger = shot;
    box.showModal();
    document.documentElement.classList.add("shotbox-open");
    box.querySelector(".shotbox-x").focus({ preventScroll: true });
  }));
})();
