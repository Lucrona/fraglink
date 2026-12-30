/* Profile loading skeleton: show the view this address will draw, before first paint.
   app.js replaces the whole skeleton when the profile answers. */
(function () {
  var root = document.querySelector("[data-skel]");
  if (!root) return;
  var bits = location.pathname.split("/").filter(Boolean); // u, name, view, ...
  var view = bits.length === 3 ? bits[2] : "overview";
  if (view === "milestones" || view === "wow") { // no banner, and their own layout
    root.outerHTML = '<p class="empty wrap sk-plain">Loading…</p>';
    return;
  }
  if (["games", "activity", "friends", "media"].indexOf(view) < 0) view = "overview";
  if (view !== "overview") root.querySelector(".pbanner").classList.add("pbanner-sub");
  root.querySelectorAll("[data-pane]").forEach(function (el) { el.hidden = el.getAttribute("data-pane") !== view; });
  root.querySelectorAll("[data-ptab]").forEach(function (a) { a.classList.toggle("on", a.getAttribute("data-ptab") === view); });
  if (matchMedia("(max-width:768px)").matches) {
    var rig = root.querySelector("[data-skrig]");
    if (rig) rig.classList.add("rig-collapse");
  }
})();
