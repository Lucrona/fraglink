/* Puts the chosen theme's class on <html> before the first paint. Load it in <head>.
   The app passes the saved theme in the window URL (?theme=); the browser preview
   uses ?set={"theme":...}. Anything unknown is Cobalt, which needs no class.
   With data-follow (splash, toast) the window also follows later changes. */
(() => {
  'use strict';
  const T = window.__TAURI__;
  const apply = t => ['flat-navy', 'flat-grey', 'charcoal'].forEach(n =>
    document.documentElement.classList.toggle('theme-' + n, t === n));
  const q = new URLSearchParams(location.search);
  let theme = q.get('theme');
  if (!T) {
    try { theme = JSON.parse(q.get('set') || '{}').theme || theme; } catch (e) { /* preview only */ }
  }
  apply(theme);
  if (!T || !document.currentScript.hasAttribute('data-follow')) return;
  let changed = false;
  T.event.listen('fraglink://settings', ({ payload: [k, v] }) => {
    if (k === 'theme') { changed = true; apply(v); }
  })
    // read once more: the theme may have changed while this window was opening
    .then(() => T.core.invoke('get_settings'))
    .then(st => { if (!changed) apply(st.settings.theme); })
    .catch(() => { /* keep the theme from the URL */ });
})();
