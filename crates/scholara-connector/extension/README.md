# Scholara browser extension (Manifest V3)

One-click save of the current page into your local Scholara library,
with its embedded citation metadata, its advertised PDF, and your
choice of collection and tags. The extension talks only to your own
`scholara-connector` on `127.0.0.1`. When the page carries a DOI or
arXiv id, the connector may look that identifier up on CrossRef /
arXiv to fill in whatever metadata the page itself did not state —
if that lookup fails or you are offline, the save still lands
exactly as submitted.

## Run the connector

```sh
scholara-connector            # or: cargo run -p scholara-connector
# connector on http://127.0.0.1:21984 db=./library.sqlite
# generated bearer token (this run only): <token>
```

Copy the token from the connector's console (or start it with
`--bearer <token>` / `SCHOLARA_BEARER=<token>` to choose your own).

## Install (Chromium browsers: Chrome, Edge, Brave, …)

1. Open `chrome://extensions`
2. Enable **Developer mode**
3. **Load unpacked** → select this `extension/` directory
4. Click the Scholara toolbar icon on any page, paste the bearer token
   once (it is kept in local extension storage), and hit
   **Save to Scholara**

Firefox: `about:debugging` → **This Firefox** → **Load Temporary
Add-on…** → pick `manifest.json` in this directory.

## What it saves

- Title and URL of the active tab (title editable before saving; the
  page's bibliographic title is prefilled when it has one).
- The page's embedded metadata, harvested generically from public
  standards — HighWire `citation_*` tags (authors, date, journal,
  volume, issue, pages, publisher, ISBN, ISSN, DOI/arXiv/PMID,
  abstract, keywords), Dublin Core `DC.*`, schema.org JSON-LD,
  OpenGraph, and COinS. This is clean-room generic capture, not a
  site-translator corpus: a page embedding none of these saves as
  title + URL.
- The PDF the page advertises (`citation_pdf_url`), downloaded by
  the connector through its validated attach path (`%PDF-` check +
  size cap) and attached to the record. If the download fails, the
  metadata save still lands and the popup says so.
- Your pick of collection (subcollections indented) and tags
  (existing tags as checkboxes, plus new comma-separated ones),
  loaded from the connector's authenticated `/v1/collections` and
  `/v1/tags` endpoints.
- arXiv abs/pdf pages are saved as preprints, PubMed article pages
  and doi.org links as journal articles (hand-written URL rules);
  the connector also detects a DOI/arXiv id in the saved URL itself.
- The connector resolves the DOI/arXiv/ISBN/PMID and fills only the
  fields the page left missing — submitted values always win, and
  saving a paper already in the library files onto the existing
  record instead of duplicating it.

## Notes

- The extension needs the connector running locally; without it the
  popup says so instead of failing silently.
- Saving goes through the connector → daemon path, so the
  single-writer rule holds: the browser never touches `library.sqlite`.
