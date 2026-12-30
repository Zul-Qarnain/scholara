// Save the active tab to the local scholara-connector (POST /v1/save).
//
// Clean-room generic capture: the popup harvests the page's embedded
// metadata from public standards only — HighWire citation_* meta tags,
// Dublin Core DC.*, schema.org JSON-LD, OpenGraph, and COinS — and
// sends it as `embedded: {citation, dublin_core, json_ld, open_graph,
// coins}`. The connector maps it onto the library's rich fields,
// resolves a DOI/arXiv/ISBN/PMID for anything still missing, files
// the save into the picked collection with the picked tags, and
// downloads the page's citation_pdf_url when it advertises one.
// Three hand-written URL rules (arXiv abs/pdf, PubMed, doi.org) set
// the item kind; everything else is generic.

const DEFAULT_SERVER = "http://127.0.0.1:21984";

const $ = (id) => document.getElementById(id);
const statusEl = $("status");

function setStatus(text, kind) {
  statusEl.textContent = text;
  statusEl.className = kind || "";
}

// Item kind from public URL structure alone: an arXiv abs/pdf page is
// a preprint (its id starts with the submission year-month, e.g.
// 1706.03762 → 2017); a PubMed article page or a doi.org link is a
// journal article. The connector applies the same rules server-side.
function detect(url) {
  const arxiv = url.match(/arxiv\.org\/(?:abs|pdf)\/(\d{4})\.(\d{4,5})/);
  if (arxiv) {
    return { item_type: "preprint", year: 2000 + parseInt(arxiv[1].slice(0, 2), 10) };
  }
  if (/arxiv\.org\/(?:abs|pdf)\/[a-z-]+\/\d{7}/.test(url)) {
    return { item_type: "preprint" };
  }
  if (/pubmed\.ncbi\.nlm\.nih\.gov\/\d+\/?/.test(url)) {
    return { item_type: "journal_article" };
  }
  if (/doi\.org\/10\.\d{4,9}\//.test(url)) {
    return { item_type: "journal_article" };
  }
  return {};
}

// The page's embedded metadata, harvested in the tab via the
// scripting API (activeTab grants access for this click); restricted
// pages (chrome://, the web store, …) simply yield an empty capture
// and the save falls back to title + URL.
let embedded = null;

async function readEmbedded(tabId) {
  try {
    const [hit] = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => {
        const metas = [...document.querySelectorAll("meta")];
        const byName = (name) =>
          metas
            .filter(
              (m) =>
                (m.getAttribute("name") || m.getAttribute("property") || "")
                  .trim()
                  .toLowerCase() === name,
            )
            .map((m) => (m.getAttribute("content") || "").trim())
            .filter(Boolean);
        const one = (name) => byName(name)[0] || undefined;
        const abs = (value) => {
          if (!value) return undefined;
          try {
            return new URL(value, document.baseURI).href;
          } catch {
            return value;
          }
        };

        const citation = {
          title: one("citation_title"),
          authors: byName("citation_author"),
          date:
            one("citation_date") ||
            one("citation_publication_date") ||
            one("citation_online_date"),
          journal_title: one("citation_journal_title"),
          conference_title: one("citation_conference_title"),
          volume: one("citation_volume"),
          issue: one("citation_issue"),
          firstpage: one("citation_firstpage"),
          lastpage: one("citation_lastpage"),
          publisher: one("citation_publisher"),
          isbn: one("citation_isbn"),
          issn: one("citation_issn"),
          doi: one("citation_doi"),
          arxiv_id: one("citation_arxiv_id"),
          pmid: one("citation_pmid"),
          pdf_url: abs(one("citation_pdf_url")),
          abstract_text: one("citation_abstract"),
          keywords: byName("citation_keywords"),
        };

        const dc = (field) => [
          ...byName(`dc.${field}`),
          ...byName(`dcterms.${field}`),
        ];
        const dublinCore = {
          title: dc("title")[0],
          creator: dc("creator"),
          date: dc("date")[0] || dc("issued")[0],
          publisher: dc("publisher")[0],
          identifier: dc("identifier"),
          source: dc("source")[0] || dc("ispartof")[0],
          description: dc("description")[0] || dc("abstract")[0],
          subject: dc("subject"),
          type: dc("type")[0],
        };

        // First parseable JSON-LD block that looks bibliographic.
        let jsonLd;
        for (const script of document.querySelectorAll(
          'script[type="application/ld+json"]',
        )) {
          try {
            const parsed = JSON.parse(script.textContent || "");
            const nodes = Array.isArray(parsed)
              ? parsed
              : parsed["@graph"] || [parsed];
            const kinds = [
              "ScholarlyArticle",
              "Article",
              "Book",
              "Chapter",
              "Thesis",
              "Report",
              "WebPage",
            ];
            if (
              nodes.some(
                (n) =>
                  n &&
                  (kinds.includes(n["@type"]) || n.headline || n.name),
              )
            ) {
              jsonLd = parsed;
              break;
            }
          } catch {
            // A broken JSON-LD block never blocks the save.
          }
        }

        const openGraph = {
          title: one("og:title"),
          description: one("og:description") || one("description"),
          type: one("og:type"),
          url:
            one("og:url") ||
            document
              .querySelector('link[rel="canonical"]')
              ?.getAttribute("href") ||
            undefined,
          site_name: one("og:site_name"),
          authors: [...byName("article:author"), ...byName("author")],
          published_time: one("article:published_time"),
        };

        // COinS: OpenURL KEV in a Z3988 span's title attribute.
        const coins = {};
        const span = document.querySelector(".Z3988");
        const kev = span?.getAttribute("title") || "";
        for (const pair of kev.split("&")) {
          const at = pair.indexOf("=");
          if (at < 0) continue;
          const key = decodeURIComponent(pair.slice(0, at))
            .trim()
            .toLowerCase();
          const value = decodeURIComponent(
            pair.slice(at + 1).replace(/\+/g, " "),
          ).trim();
          if (key && value) (coins[key] ||= []).push(value);
        }

        return {
          citation,
          dublin_core: dublinCore,
          json_ld: jsonLd,
          open_graph: openGraph,
          coins,
        };
      },
    });
    return hit?.result || null;
  } catch {
    return null;
  }
}

// A one-line summary of what the capture found, so the user sees the
// metadata before saving (textContent only — never page HTML).
function describeCapture(cap) {
  if (!cap) return "";
  const c = cap.citation || {};
  const ld = Array.isArray(cap.json_ld) ? cap.json_ld[0] : cap.json_ld;
  const authors = c.authors?.length
    ? c.authors
    : cap.dublin_core?.creator?.length
      ? cap.dublin_core.creator
      : [];
  const bits = [];
  if (authors.length) {
    bits.push(
      authors.slice(0, 3).join("; ") + (authors.length > 3 ? " et al." : ""),
    );
  }
  const venue = c.journal_title || c.conference_title || cap.open_graph?.site_name;
  if (venue) bits.push(venue);
  const date = c.date || ld?.datePublished || cap.open_graph?.published_time;
  if (date) bits.push(String(date).slice(0, 10));
  if (c.doi) bits.push(`DOI ${c.doi}`);
  if (c.arxiv_id) bits.push(`arXiv:${c.arxiv_id}`);
  if (c.pmid) bits.push(`PMID ${c.pmid}`);
  if (c.pdf_url) bits.push("PDF will be attached");
  return bits.join(" · ");
}

function connectorBase() {
  return $("server").value.trim().replace(/\/+$/, "");
}

// Load the collection/tag pickers from the connector. Failure is not
// fatal: the save still works, just unfiled and untagged.
async function loadPickers() {
  const server = connectorBase();
  const token = $("token").value.trim();
  if (!server || !token) return;
  const headers = { Authorization: `Bearer ${token}` };
  try {
    const [colResp, tagResp] = await Promise.all([
      fetch(`${server}/v1/collections`, { headers }),
      fetch(`${server}/v1/tags`, { headers }),
    ]);
    if (!colResp.ok || !tagResp.ok) {
      throw new Error(`HTTP ${colResp.status}/${tagResp.status}`);
    }
    const { collections } = await colResp.json();
    const { tags } = await tagResp.json();
    fillCollections(collections || []);
    fillTags(tags || []);
  } catch (e) {
    setStatus(
      `Could not load collections/tags (${e.message || e}) — saving still works.`,
      "err",
    );
  }
}

function fillCollections(collections) {
  const select = $("collection");
  const picked = select.value;
  select.textContent = "";
  const none = document.createElement("option");
  none.value = "";
  none.textContent = "No collection (unfiled)";
  select.appendChild(none);
  // Indent subcollections under their parents (flat list + parent_id).
  const byParent = new Map();
  for (const col of collections) {
    const key = col.parent_id || "";
    if (!byParent.has(key)) byParent.set(key, []);
    byParent.get(key).push(col);
  }
  const seen = new Set();
  const walk = (parentId, depth) => {
    for (const col of byParent.get(parentId) || []) {
      if (seen.has(col.id)) continue;
      seen.add(col.id);
      const option = document.createElement("option");
      option.value = col.id;
      option.textContent = `${"  ".repeat(depth)}${col.name}`;
      select.appendChild(option);
      walk(col.id, depth + 1);
    }
  };
  walk("", 0);
  for (const col of collections) {
    if (!seen.has(col.id)) walk(col.parent_id || "", 0);
    if (!seen.has(col.id)) {
      seen.add(col.id);
      const option = document.createElement("option");
      option.value = col.id;
      option.textContent = col.name;
      select.appendChild(option);
    }
  }
  select.value = picked;
}

function fillTags(tags) {
  const list = $("tag-list");
  const checked = new Set(
    [...list.querySelectorAll("input:checked")].map((i) => i.value),
  );
  list.textContent = "";
  if (!tags.length) {
    const empty = document.createElement("span");
    empty.className = "empty";
    empty.textContent = "No tags yet — add one below.";
    list.appendChild(empty);
    return;
  }
  for (const { tag, count } of tags) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = tag;
    box.checked = checked.has(tag);
    const text = document.createElement("span");
    text.textContent = count ? `${tag} (${count})` : tag;
    label.appendChild(box);
    label.appendChild(text);
    list.appendChild(label);
  }
}

function pickedTags() {
  const checked = [...$("tag-list").querySelectorAll("input:checked")].map(
    (i) => i.value,
  );
  const fresh = $("new-tags")
    .value.split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  return [...new Set([...checked, ...fresh])];
}

async function init() {
  const saved = await chrome.storage.local.get(["server", "token"]);
  $("server").value = saved.server || DEFAULT_SERVER;
  $("token").value = saved.token || "";

  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab) {
    $("url").value = tab.url || "";
    if (tab.id !== undefined) embedded = await readEmbedded(tab.id);
    // The bibliographic title beats the tab title when the page has one.
    const ld = Array.isArray(embedded?.json_ld)
      ? embedded.json_ld[0]
      : embedded?.json_ld;
    $("title").value =
      embedded?.citation?.title ||
      ld?.headline ||
      embedded?.dublin_core?.title ||
      embedded?.open_graph?.title ||
      tab.title ||
      "";
    $("detected").textContent = describeCapture(embedded);
  }
  await loadPickers();
  $("title").focus();
  $("title").select();
}

$("server").addEventListener("change", loadPickers);
$("token").addEventListener("change", loadPickers);

$("save").addEventListener("click", async () => {
  const title = $("title").value.trim();
  const url = $("url").value.trim();
  const server = connectorBase();
  const token = $("token").value.trim();
  if (!title) return setStatus("Title must not be empty.", "err");
  if (!server) return setStatus("Server must not be empty.", "err");
  if (!token) return setStatus("Bearer token is required (see the connector console).", "err");

  await chrome.storage.local.set({ server, token });
  const body = {
    title,
    url: url || undefined,
    ...detect(url),
    embedded: embedded || undefined,
    collection_id: $("collection").value || undefined,
    tags: pickedTags(),
  };
  setStatus("Saving…");
  try {
    const resp = await fetch(`${server}/v1/save`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify(body),
    });
    const text = await resp.text();
    if (!resp.ok) {
      setStatus(`Connector answered HTTP ${resp.status}: ${text.slice(0, 200)}`, "err");
      return;
    }
    const saved = JSON.parse(text);
    const lines = [
      saved.duplicate
        ? "Already in your library — filed onto the existing record."
        : "Saved to your library.",
    ];
    if (saved.pdf_status === "attached") {
      lines.push(`PDF attached (${saved.attachment?.filename || "paper.pdf"}).`);
    } else if (saved.pdf_status === "failed") {
      lines.push(`PDF could not be attached: ${saved.pdf_error || "download failed"}`);
    }
    lines.push(saved.deep_link || saved.id || "");
    setStatus(lines.join("\n"), "ok");
  } catch (e) {
    setStatus(`Could not reach the connector at ${server} — is scholara-connector running? (${e.message || e})`, "err");
  }
});

init();
