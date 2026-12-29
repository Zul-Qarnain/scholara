// Save the active tab to the local scholara-connector (POST /v1/save).
// The connector contract: {title, url?, item_type?, year?, doi?,
// arxiv_id?} with `Authorization: Bearer <token>`; item_type uses the
// library's own spellings (preprint, journal_article, …), omitted means
// web_page. When the page carries citation meta tags, the DOI / arXiv id
// rides along so the connector can resolve full metadata for the save.

const DEFAULT_SERVER = "http://127.0.0.1:21984";

const $ = (id) => document.getElementById(id);
const statusEl = $("status");

function setStatus(text, kind) {
  statusEl.textContent = text;
  statusEl.className = kind || "";
}

// Guess the item kind from the URL alone: an arXiv abs/pdf page is a
// preprint (its id starts with the submission year-month, e.g.
// 1706.03762 → 2017); a doi.org link is a journal article.
function detect(url) {
  const arxiv = url.match(/arxiv\.org\/(?:abs|pdf)\/(\d{4})\.(\d{4,5})/);
  if (arxiv) {
    return { item_type: "preprint", year: 2000 + parseInt(arxiv[1].slice(0, 2), 10) };
  }
  if (/doi\.org\/10\.\d{4,9}\//.test(url)) {
    return { item_type: "journal_article" };
  }
  return {};
}

// Identifiers harvested from the page's citation meta tags, when present.
let pageIds = {};

// Read citation_doi / citation_arxiv_id from the active tab. Runs in the
// page via the scripting API (activeTab grants access for this click);
// restricted pages (chrome://, the web store, …) simply yield nothing.
async function readCitationIds(tabId) {
  try {
    const [hit] = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => {
        const meta = (name) =>
          document
            .querySelector(`meta[name="${name}" i]`)
            ?.getAttribute("content")
            ?.trim() || undefined;
        const first = meta("citation_firstpage");
        const last = meta("citation_lastpage");
        return {
          doi: meta("citation_doi"),
          arxiv_id: meta("citation_arxiv_id"),
          isbn: meta("citation_isbn"),
          pmid: meta("citation_pmid"),
          container_title:
            meta("citation_journal_title") || meta("citation_conference_title"),
          volume: meta("citation_volume"),
          issue: meta("citation_issue"),
          pages: first && last ? `${first}-${last}` : first,
          publisher: meta("citation_publisher"),
          issn: meta("citation_issn"),
        };
      },
    });
    return hit?.result || {};
  } catch {
    return {};
  }
}

async function init() {
  const saved = await chrome.storage.local.get(["server", "token"]);
  $("server").value = saved.server || DEFAULT_SERVER;
  $("token").value = saved.token || "";

  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab) {
    // textContent/value only — page data is never injected as HTML.
    $("title").value = tab.title || "";
    $("url").value = tab.url || "";
    if (tab.id !== undefined) pageIds = await readCitationIds(tab.id);
  }
  $("title").focus();
  $("title").select();
}

$("save").addEventListener("click", async () => {
  const title = $("title").value.trim();
  const url = $("url").value.trim();
  const server = $("server").value.trim().replace(/\/+$/, "");
  const token = $("token").value.trim();
  if (!title) return setStatus("Title must not be empty.", "err");
  if (!server) return setStatus("Server must not be empty.", "err");
  if (!token) return setStatus("Bearer token is required (see the connector console).", "err");

  await chrome.storage.local.set({ server, token });
  const body = {
    title,
    url: url || undefined,
    ...detect(url),
    doi: pageIds.doi || undefined,
    arxiv_id: pageIds.arxiv_id || undefined,
    isbn: pageIds.isbn || undefined,
    pmid: pageIds.pmid || undefined,
    container_title: pageIds.container_title || undefined,
    volume: pageIds.volume || undefined,
    issue: pageIds.issue || undefined,
    pages: pageIds.pages || undefined,
    publisher: pageIds.publisher || undefined,
    issn: pageIds.issn || undefined,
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
    setStatus(`Saved to your library.\n${saved.deep_link || saved.id || ""}`, "ok");
  } catch (e) {
    setStatus(`Could not reach the connector at ${server} — is scholara-connector running? (${e.message || e})`, "err");
  }
});

init();
