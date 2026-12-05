/* Scholara web app — vanilla JS against the /v1 JSON API. */
(function () {
  "use strict";
  var TOKEN = window.SCHOLARA_TOKEN || "";
  var state = { items: [], filter: "", tag: null, selected: null, tags: {} };

  function $(id) { return document.getElementById(id); }
  function esc(s) {
    return String(s == null ? "" : s).replace(/[&<>"']/g, function (c) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c];
    });
  }

  async function api(method, path, body) {
    var opts = { method: method, headers: { Authorization: "Bearer " + TOKEN } };
    if (body !== undefined) {
      opts.headers["Content-Type"] = "application/json";
      opts.body = JSON.stringify(body);
    }
    var r = await fetch(path, opts);
    if (!r.ok) {
      var t = await r.text().catch(function () { return r.statusText; });
      throw new Error(r.status + " " + t);
    }
    var ct = r.headers.get("content-type") || "";
    return ct.indexOf("application/json") >= 0 ? r.json() : r.text();
  }

  function setNet(ok) {
    var d = $("net");
    d.className = "dot " + (ok ? "ok" : "bad");
    d.title = ok ? "connected" : "disconnected";
  }

  async function refresh() {
    try {
      var q = state.filter ? "?query=" + encodeURIComponent(state.filter) + "&limit=200" : "?limit=200";
      var page = await api("GET", "/v1/search" + q);
      var items = page.items || [];
      if (state.tag) items = items.filter(function (it) { return (it.tags || []).indexOf(state.tag) >= 0; });
      state.items = items;
      setNet(true);
      renderList();
      renderTags();
    } catch (e) {
      setNet(false);
    }
  }

  function renderList() {
    var box = $("items");
    $("count").textContent = state.items.length + " shown";
    $("list-title").textContent = state.tag ? "Tag: " + state.tag : state.filter ? "Search results" : "All papers";
    if (!state.items.length) {
      box.innerHTML = '<p class="muted">No papers yet — hit <b>+ Add</b> to save your first one.</p>';
      return;
    }
    box.innerHTML = state.items.map(function (it) {
      var tags = (it.tags || []).map(function (t) { return '<span class="pill">#' + esc(t) + "</span>"; }).join("");
      return (
        '<div class="card' + (state.selected === it.id ? " sel" : "") + '" data-id="' + esc(it.id) + '">' +
        "<h3>" + esc(it.title) + "</h3>" +
        '<div class="meta">' + esc(it.creators || "Unknown") + (it.year ? " · " + it.year : "") + "</div>" +
        tags + "</div>"
      );
    }).join("");
    Array.prototype.forEach.call(box.querySelectorAll(".card"), function (el) {
      el.addEventListener("click", function () { selectItem(el.getAttribute("data-id")); });
    });
  }

  function renderTags() {
    var counts = {};
    state.items.forEach(function (it) {
      (it.tags || []).forEach(function (t) { counts[t] = (counts[t] || 0) + 1; });
    });
    var names = Object.keys(counts).sort();
    $("tags").innerHTML = names.length
      ? names.map(function (t) {
          return '<span class="tag' + (state.tag === t ? " on" : "") + '" data-t="' + esc(t) + '">#' + esc(t) + " " + counts[t] + "</span>";
        }).join("")
      : '<span class="muted">no tags yet</span>';
    Array.prototype.forEach.call($("tags").querySelectorAll(".tag"), function (el) {
      el.addEventListener("click", function () {
        state.tag = state.tag === el.getAttribute("data-t") ? null : el.getAttribute("data-t");
        renderList(); renderTags();
      });
    });
    var total = state.items.length;
    $("stats").innerHTML = total + "<small>papers in view</small>";
  }

  async function selectItem(id) {
    state.selected = id;
    renderList();
    var box = $("details");
    box.innerHTML = '<p class="muted">loading…</p>';
    try {
      var res = await api("GET", "/v1/items/" + encodeURIComponent(id));
      var it = res.item;
      var tags = (it.tags || []).map(function (t) { return '<span class="pill">#' + esc(t) + "</span>"; }).join("");
      var creators = (it.creators || []).map(function (c) {
        return esc(c.family_name + ", " + c.given_name);
      }).join("; ");
      box.innerHTML =
        "<h2>" + esc(it.title) + "</h2>" +
        '<div class="meta">' + esc(creators || "Unknown") + (it.year ? " · " + it.year : "") + "</div>" +
        "<div>" + tags + "</div>" +
        '<dl class="kv">' +
        "<dt>type</dt><dd>" + esc(typeof it.item_type === "string" ? it.item_type : JSON.stringify(it.item_type)) + "</dd>" +
        (it.doi ? "<dt>doi</dt><dd>" + esc(it.doi) + "</dd>" : "") +
        (it.url ? '<dt>link</dt><dd><a href="' + esc(it.url) + '" target="_blank" rel="noreferrer">' + esc(it.url) + "</a></dd>" : "") +
        "<dt>deep link</dt><dd><code>" + esc(res.deep_link || ("scholara://item/" + it.id)) + "</code></dd>" +
        "</dl>" +
        '<div class="row">' +
        '<button class="btn" id="d-export" type="button">Export BibTeX</button>' +
        '<button class="btn" id="d-delete" type="button">Delete</button>' +
        "</div><div id=dl></div>";
      $("d-export").addEventListener("click", function () { exportIds([it.id]); });
      $("d-delete").addEventListener("click", async function () {
        if (!confirm("Delete this item?")) return;
        await api("DELETE", "/v1/items/" + encodeURIComponent(it.id));
        state.selected = null;
        box.innerHTML = '<div class="empty">Select a paper to see details.</div>';
        refresh();
      });
    } catch (e) {
      box.innerHTML = '<p class="muted">failed to load: ' + esc(e.message) + "</p>";
    }
  }

  async function exportIds(ids) {
    try {
      var r = await fetch("/v1/export", {
        method: "POST",
        headers: { Authorization: "Bearer " + TOKEN, "Content-Type": "application/json" },
        body: JSON.stringify({ ids: ids }),
      });
      if (!r.ok) throw new Error(await r.text());
      var text = await r.text();
      var a = document.createElement("a");
      a.href = URL.createObjectURL(new Blob([text], { type: "text/x-bibtex" }));
      a.download = "scholara-export.bib";
      document.body.appendChild(a); a.click();
      setTimeout(function () { URL.revokeObjectURL(a.href); a.remove(); }, 500);
    } catch (e) {
      alert("Export failed: " + e.message);
    }
  }

  function wireAdd() {
    $("add-open").addEventListener("click", function () {
      $("addbar").classList.toggle("hidden");
      $("f-title").focus();
    });
    $("add-cancel").addEventListener("click", function () {
      $("addbar").classList.add("hidden");
    });
    $("add-go").addEventListener("click", async function () {
      var msg = $("add-msg");
      msg.textContent = "saving…";
      try {
        var body = { title: $("f-title").value, item_type: $("f-type").value || undefined };
        var y = parseInt($("f-year").value, 10);
        if (!isNaN(y)) body.year = y;
        if ($("f-url").value.trim()) body.url = $("f-url").value.trim();
        await api("POST", "/v1/save", body);
        msg.textContent = "saved.";
        $("f-title").value = ""; $("f-year").value = ""; $("f-url").value = "";
        setTimeout(function () { $("addbar").classList.add("hidden"); msg.textContent = ""; }, 600);
      } catch (e) {
        msg.textContent = "failed: " + e.message;
      }
    });
    $("export-all").addEventListener("click", function () {
      exportIds(state.items.map(function (it) { return it.id; }));
    });
  }

  function wireSearch() {
    var t = null;
    $("q").addEventListener("input", function (e) {
      clearTimeout(t);
      t = setTimeout(function () {
        state.filter = e.target.value.trim();
        state.selected = null;
        refresh();
      }, 250);
    });
  }

  function wireLive() {
    try {
      var es = new EventSource("/v1/events?token=" + encodeURIComponent(TOKEN));
      es.onmessage = function () { refresh(); };
      es.onerror = function () { setNet(false); };
    } catch (e) { /* live updates unavailable; manual refresh still works */ }
  }

  async function boot() {
    try {
      var h = await fetch("/health").then(function (r) { return r.json(); });
      setNet(!!h.ok);
    } catch (e) { setNet(false); }
    wireAdd(); wireSearch(); wireLive();
    refresh();
    setInterval(refresh, 30000);
  }

  document.addEventListener("DOMContentLoaded", boot);
})();
