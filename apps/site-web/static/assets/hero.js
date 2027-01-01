/* Signed-out homepage hero: first visit stays on hero-fraglink.webp.
   Returning visits pick a weighted background and never repeat the last one. */
(function () {
  var img = document.getElementById("hero-bg");
  if (!img) return;
  var HEROES = [
    { id: "fraglink", w: 30 },
    { id: "sci-fi", w: 14 },
    { id: "rpg-mmo", w: 14 },
    { id: "survival", w: 14 },
    { id: "shooter", w: 14 },
    { id: "building-sim", w: 14 }
  ];
  var VISITED = "fraglink_hero_visited", LAST = "fraglink_hero_last", SESSION = "fraglink_hero_session";
  function apply(id) {
    if (img.getAttribute("data-hero") === id && img.getAttribute("srcset")) return;
    img.srcset = "/assets/hero-" + id + "-800.webp 800w, /assets/hero-" + id + ".webp 1920w";
    img.src = "/assets/hero-" + id + ".webp";
    img.setAttribute("data-hero", id);
  }
  var visited = null, last = null, sessionId = null;
  try {
    visited = localStorage.getItem(VISITED);
    last = localStorage.getItem(LAST);
    sessionId = sessionStorage.getItem(SESSION);
  } catch (e) {}
  var id = "fraglink";
  if (sessionId) {
    id = sessionId;
  } else if (visited) {
    var pool = HEROES.filter(function (h) { return h.id !== last; });
    if (!pool.length) pool = HEROES.slice();
    var total = pool.reduce(function (s, h) { return s + h.w; }, 0);
    var r = Math.random() * total;
    for (var i = 0; i < pool.length; i++) {
      r -= pool[i].w;
      if (r <= 0) { id = pool[i].id; break; }
    }
  }
  apply(id);
  try {
    localStorage.setItem(VISITED, "1");
    localStorage.setItem(LAST, id);
    sessionStorage.setItem(SESSION, id);
  } catch (e) {}
})();
