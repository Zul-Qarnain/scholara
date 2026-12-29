# Scholara browser extension (Manifest V3)

One-click save of the current page into your local Scholara library.
The extension talks only to your own `scholara-connector` on
`127.0.0.1`. When the page carries a DOI or arXiv id, the connector
may look that identifier up on CrossRef / arXiv to fill in metadata
(authors, year, abstract) — if that lookup fails or you are offline,
the save still lands exactly as submitted.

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

- Title and URL of the active tab (editable before saving).
- The page's `citation_doi` / `citation_arxiv_id` meta tags, when it
  has them, so the connector can resolve full metadata.
- arXiv abs/pdf pages are saved as preprints, with the year taken from
  the arXiv id; doi.org links as journal articles; everything else as
  a web page.
- The connector also detects a DOI/arXiv id in the saved URL itself,
  resolves it, and fills only the fields the save left missing —
  submitted values always win.

## Notes

- The extension needs the connector running locally; without it the
  popup says so instead of failing silently.
- Saving goes through the connector → daemon path, so the
  single-writer rule holds: the browser never touches `library.sqlite`.
