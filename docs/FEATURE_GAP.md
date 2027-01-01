# Feature gap: Scholara compared with Zotero

This is an honest map of where Scholara stands next to
[Zotero](https://www.zotero.org/), the reference manager most people will
compare it with. It exists so contributors can see what is real, what is
half-built, and where help would matter most — without having to reverse
engineer the codebase first. If a row here disagrees with the code, the
code wins and this file has a bug; please fix it in your PR.

- Last audited: 2026-12-29, against Scholara `0.1.0-alpha.3`; updated
  2027-01-01 for the alpha.11 mobile bug-fix release, and
  2026-12-30 for alpha.4 and the unreleased Phase 3 work (saved
  searches, PDF passage search, tag management, empty trash, metadata
  editing, reading queue, retraction checks, related items, RSS/Atom
  feeds), listed under
  [Recently landed](#recently-landed-in-010-alpha3-and-alpha4).
- Clean-room rule: feature ideas only, described in our own words. No
  Zotero or Rotero code, assets, or text is copied anywhere in this
  project. Zotero is AGPL-3.0; Scholara is Apache-2.0. Please keep it
  that way — implement from behaviour and public format specs, never by
  porting their code or translator corpus.
- How status was judged: Zotero's side comes from zotero.org and its
  support pages (see [Sources](#sources)). Scholara's side was checked in
  the code — schema in `crates/scholara-db`, IPC dispatch in
  `crates/scholara-ipc`, CLI subcommands in `crates/scholara-cli`, UI
  wiring in `crates/scholara-ui`, and caller searches for library
  functions. A function whose only callers are its own tests counts as
  **partial (unwired)**, not done.
- Status words: **done** = a user can complete the workflow end to end
  (storage, mutation path, and a UI/CLI/API surface), **partial** = some
  layer exists but the workflow cannot be finished, **missing** = no code.
  Impact and effort are rough contributor guidance (H/M/L and S/M/L);
  effort means reaching a tested, wired first version, not full parity
  with Zotero.

## Recently landed in 0.1.0-alpha.3, alpha.4, alpha.11 and Unreleased

These were gaps in the audit and have since been implemented; the
Unreleased items are on `main` but not in a tagged release yet. See
the [changelog](../CHANGELOG.md).

### In 0.1.0-alpha.11

- **Mobile bug-fix release.** Android and iOS backup/restore safety,
  multi-key duplicate checks, cancellable identifier fetch, rotation
  state, Dynamic Type and font-scale layout, collections assignment,
  theme and import fixes, and CI screenshot assertions. Mobile sync
  and PDF attachment storage remain unwired, and iOS remains an
  unsigned Simulator build.

### Unreleased (Phase 3)

- **Saved searches, tag colours/management, bulk empty trash,
  inspector metadata editing** — all wired desktop + CLI, with saved
  searches and tag changes syncing through the op log.
- **PDF full-text indexing + grounded passage search** — attach,
  download or import indexes in the background; desktop, CLI and MCP
  return page + snippet + bounding box.
- **Multi-tag filter + subcollections** — sidebar tags multi-select
  with match-all/any and clear (`list --tag a --tag b [--tag-mode any]`
  on the CLI); collections render as an indented expand/collapse tree
  with create-subcollection, rollup/own counts and a recursive view,
  cycle/missing-parent creation refused, delete reparents children
  (papers stay), and the tree syncs through the op log
  (`collection create --parent`, `collection list|rename|delete`).
- **MCP depth, S3/R2 sync, WebDAV in the app, Intel Mac asset.**
  MCP is 12 tools: the citation graph returns real related-item and
  duplicate-group edges to depth 3, `add_paper` takes full rich
  metadata, and `get_item`/`get_paper` include related items,
  attachments and an annotations summary. Group sync gains an
  S3-compatible transport (AWS S3/Cloudflare R2/MinIO, hand-written
  SigV4, environment-only keys, ops + blobs; CLI/daemon, mock-tested,
  live buckets untested). The desktop Sync dialog gains WebDAV
  (URL/username remembered, password session-only, Test connection).
  The release workflow builds a macOS x86_64 asset from the next tag.
- **Desktop polish (#13, #14, #16, #17)** — trash asks for
  confirmation like permanent delete does; the command palette
  searches the whole library, not the loaded page; capped tag lists
  show "+N more" (tooltip/expand); the window minimum is 1024x640.
- **Reading queue** (unread/reading/read + priority, remembered PDF
  page), **CrossRef retraction checks**, **related items** (synced),
  and **RSS/Atom feeds** refreshed manually into a collection.
- **Headless GPUI window tests (#15) and a pure-Rust PDF text
  fallback (#18, first slice).** The desktop crate now has
  `#[gpui::test]` window-behaviour tests (gpui-pre 0.3.14
  `test-support`, dev-dependency only): the real root window opens on
  a seeded fake library and renders it, `ctrl-k` opens the command
  palette through the key context, typing in the palette searches the
  whole library, and the delete-confirmation dialog opens over the
  workspace — all with no display server, in the existing desktop CI
  job. When the PDFium shared library is missing, a pure-Rust
  fallback backend (only `flate2`, already in the tree) now provides
  page count and text extraction — plain/`FlateDecode` content and
  object streams, page-tree inheritance, WinAnsi and `ToUnicode`
  subset fonts — so indexing, dropped-PDF identification and the
  reader's text view keep working. It cannot rasterize, has no
  outline, and says so; rendering without PDFium is still missing
  (see the roadmap plan below).

### In 0.1.0-alpha.4

- **Rich item fields.** Container (journal/proceedings/series), volume,
  issue, pages, publisher, ISBN, ISSN, edition, arXiv ID and PMID are
  now in the model and schema (existing libraries migrate in place),
  shown in the inspector DETAILS section, carried by BibLaTeX/BibTeX/
  RIS/CSL-JSON/CSV export and BibTeX/RIS import, and kept on Zotero
  import, and editable in the inspector Edit form / `scholara edit`
  with daemon-side identifier validation.
- **Add by identifier (magic wand).** One input in the desktop `+ Add`
  dialog and `scholara add --identifier <id>` (or `--doi` with no
  title) accepts a DOI (bare, `doi:`, doi.org URL), arXiv ID/URL,
  ISBN-10/13 (checksum-validated, normalised to ISBN-13) or PMID.
  Metadata resolves from CrossRef/OpenAlex, arXiv, Open Library with a
  Google Books fallback, and PubMed — free public APIs only, built
  clean-room from their public specs. Duplicates are refused by
  DOI/ISBN/arXiv/PMID/title before inserting; offline/404 adds nothing.
- **Open-access PDF auto-download.** After an identifier add, Scholara
  tries arXiv's own PDF, then Unpaywall/OpenAlex best OA locations,
  validates the `%PDF-` magic bytes and a 50 MiB cap, and attaches
  through the normal blob store. Paywalls are never bypassed; the
  outcome (downloaded / no OA copy / failed) is reported in the UI
  status line and CLI JSON.
- **Dropped-PDF identification.** `scholara add --pdf <file.pdf>`
  and the desktop `+ Add` dialog's PDF mode read the first pages in
  the daemon, extract a DOI (doi.org links and line-broken DOIs
  included), arXiv ID or ISBN, resolve through the same free APIs,
  dedupe by DOI/ISBN/arXiv/title (a duplicate attaches to the
  existing record; the exact same file again is a no-op), and
  attach + index the file. Identification or resolution failure
  saves a stub — first-page title when readable, filename
  otherwise — with the PDF attached and a clear message, so the
  file is never lost. Limits: first three pages only, no OCR for
  scanned PDFs, title is a largest-line/first-lines heuristic, and
  there is no drag-and-drop onto the window yet (path entry, like
  attach).

- **Trash, restore, permanent delete.** Deleting an item now only
  tombstones it — tags, creators, and collection memberships are kept —
  and the daemon exposes `library.trash`, `library.restore`, and
  `library.delete_permanent` over IPC, with delete/restore/purge
  operations travelling through group sync. Trash view in the desktop sidebar with restore and confirmed
  permanent delete, plus CLI `trash`, `restore`, `delete-permanent`.
  Bulk empty-trash landed in Unreleased; there is still no automatic
  purge of old trashed items.
- **Bibliography interchange.** Export to BibTeX, RIS, CSL-JSON, and CSV
  joins the existing BibLaTeX export, and the CLI can import BibTeX and
  RIS files (`scholara export --format …`, `scholara import file.bib`).
  (Rich fields joined these formats in the unreleased work above.)
- **DOI/arXiv metadata enrichment on browser capture.** When the browser
  extension saves a page, it forwards the page's `citation_doi` /
  `citation_arxiv_id` meta tags (or an identifier found in the URL), and
  the connector fills in missing fields from CrossRef or arXiv. If the
  lookup fails or you are offline, the capture is still saved exactly as
  submitted. (CLI/desktop add-by-identifier and ISBN lookup landed in
  the unreleased work above.)
- **MCP server on `rmcp` 2.1**, speaking MCP protocol `2025-11-25` with
  draft 2020-12 JSON Schemas for tool inputs. Transport is still stdio
  only.

## The short version

1. **The library core is real**: collections, tags, favorites, unfiled,
   a duplicates view, notes, a PDF reader with highlights, Zotero import,
   BibLaTeX/BibTeX/RIS/CSL-JSON/CSV export, BibTeX/RIS/CSL-JSON/CSV import, trash with
   restore, group sync over file/folder/Git/WebDAV/S3, an MCP server
   (12 tools), APA/MLA/Chicago/IEEE/Vancouver citation rendering, a
   browser extension with DOI/arXiv enrichment, a small
   local web shell, a command palette, and themes.
2. **The biggest remaining gaps are writing and capture**: five
   common citation styles render (APA 7, MLA 9, Chicago author-date,
   IEEE, Vancouver) but there is no general CSL engine for the
   thousands of other styles and no Word/LibreOffice/Google Docs
   cite-while-you-write plugin, no site translators beyond generic
   embedded-metadata capture (`citation_*`/Dublin Core/JSON-LD/
   OpenGraph/COinS + arXiv/PubMed/doi.org URL rules), and only basic
   PDF annotation tools.
3. **Sync covers the library, with stated limits.** Items,
   collections, saved searches, tag changes, related-item links,
   favorites, reading status/priority, notes, annotations and
   attachment rows travel through the op log, and attachment files
   travel as hash-verified blobs on folder/Git/WebDAV/S3 (100 MiB
   cap; the single-file exchange is rows-only). The retraction
   cache, feed settings and the last-read PDF page are local-only.
4. **Metadata is now editable** in the inspector and CLI, tags can be
   added/removed/renamed/merged/coloured, and related papers can be
   linked. Collections render as a subcollection tree with rollup
   counts, and the Zotero importer preserves the tree.

## Better than Zotero (verified today)

Only claims that work end to end today:

- **MCP-native library for AI agents** — 12 stdio tools, including
  `search_full_text` and real per-page `get_paper_chunks`.
- **Coordinate-grounded PDF passages** — search returns the paper,
  page, snippet and a line-union bounding box, not just a hit list.
- **Git group sync** — the op log can live in a Git repository as
  ordinary files (history/blame/review), alongside file, folder and
  WebDAV transports. No account or hosted cloud is required.
- **Local-first single-file library** with a single-writer daemon;
  CLI, desktop, connector and MCP all share the same library.
- **Hybrid passage ranking** — BM25 plus 384-dimension feature-hashed
  embeddings. This matches shared words, not neural meaning; it is
  not an LLM and makes no semantic-understanding claim.
- **Reading queue + retraction warnings + feed inbox in one place** —
  priority-ordered unread papers, CrossRef retraction flags before
  citing, and RSS/Atom entries saved straight into the queue.

## Matrix

Read each row as: **Zotero feature | Scholara status | evidence |
impact | effort**. For partial/missing rows, impact/effort is the
next-step guidance; the contributor list below orders the work.

| Zotero feature | Scholara status | Evidence | Impact | Effort |
|---|---|---|---|---|
| Collections (multi-membership, rename/delete, counts) | done | `item_collections` many-to-many; sidebar create/rename/delete with counts (`scholara-ui`, `scholara-db`) | — | — |
| Subcollections (tree UI, create under parent, recursive view) | done | Indented expand/collapse sidebar tree with create-child, rollup/own counts, recursive list + saved-search collection conditions, cycle/missing-parent refusal, delete reparents children, op-log sync; CLI `collection create --parent`, `list|rename|delete`; Zotero importer preserves the tree | — | — |
| Tags (add/remove/rename/delete, multi-tag filter, auto-tags) | partial | Add/remove in inspector + `scholara tag add|remove`, rename/merge/delete with op-log sync, saved-search conditions follow renames; multi-tag filter in sidebar (all/any + clear) and CLI (`list --tag a --tag b [--tag-mode any]`); no auto-tags | M | M |
| Coloured tags (assign colour, number-key toggle, dots in list) | done (no number keys) | Colour swatches in tag dialog + `scholara tag color`; coloured dots in sidebar, coloured chips in list/inspector | — | — |
| Saved searches (smart collections) | done | `saved_searches` table + op-log sync, sidebar section with live counts/results, create/edit/delete dialog, `scholara saved-search` CLI (`scholara-db`, `scholara-ui`) | — | — |
| Advanced search (field conditions, any/all, date ranges) | partial | Saved-search conditions cover title/creator/tag/collection/type/year/DOI/container/publisher/abstract/favorite/unfiled/has-PDF/reading-status/priority/retracted with contains/is/is-not/starts-with/greater/less/empty operators and match-all/any; no date-added ranges or nested groups, and the global search box is still substring + sidebar filters | M | M |
| Related items (manual bidirectional links) | done | Synced `item_relations` with tombstones, inspector link/click/unlink, CLI; trash hides, merge rewires | — | — |
| Duplicate detection | done (basic) | Grouping by DOI, then ISBN, then normalised title; Duplicates dialog in the UI; identifier add also checks arXiv/PMID before inserting. No author/year comparison | — | — |
| Duplicate merge (keep fields/tags/collections/notes/attachments) | done | Duplicates dialog "Merge all into the first record" + `scholara merge <keep> <drop>` + `library.duplicates.merge` IPC: missing fields filled, tags/collections unioned, notes/annotations/attachments moved, duplicate trashed (restorable). Moved notes, annotations and attachments and a gained favourite re-emit sync ops (dropped duplicate attachments tombstone) | — | — |
| Trash (view, restore, empty, auto-purge) | done (no auto-purge) | Delete tombstones the item and keeps its tags/creators/collections; restore, single permanent delete, bulk empty-trash with confirmation + exact count, synced delete/restore/purge ops | L | S |
| Child notes (rich text, multiple per item, searchable) | partial | `notes` table and an inspector editor, but the UI edits only the first note; plain text/Markdown body, no rich text; notes are not covered by search; they sync through the op log | M | M |
| Standalone notes | missing | `notes.item_id` is `NOT NULL`; a note item type exists but there is no standalone-note workflow | L | S–M |
| Notes from annotations (extract highlights with citations) | missing | Annotations are listed in the PDF pane; there is no extract-to-note action | M | S–M |
| PDF reader (tabs, zoom, page jump, outline, find-in-PDF, reading position) | partial | PDFium reader in the centre pane with zoom steps, page-jump input, find-in-PDF (count, stepping, overlays), outline/bookmarks panel, selectable/copyable page text, tile cache, remembered last-read page, and passage clicks opening at the matched page; without PDFium a pure-Rust text-only fallback opens the document (page count, text, find) and says rendering needs PDFium (#18 first slice); no reader tabs or per-glyph raster selection | H | M |
| EPUB / web-snapshot reader | missing | PDF only; attachments are assumed to be PDFs | L | L |
| Annotations/highlights (colours, comments, underline/note/area/ink, tags, sidebar) | partial | Click/drag line-range highlights in five colours, drawn on the page and listed in the PDF pane with comment edit, recolour and delete, synced through the op log; no underline/area/ink tools, annotation tags, or separate sidebar | H | M |
| Full-text search inside PDFs | done | Attach/download/import indexes per-page chunks with bounding boxes in the background; `scholara index` backfills; desktop IN PDFs passage section, `search --full-text`, MCP `search_full_text` + real `get_paper_chunks`; hybrid BM25 + feature-hashed embeddings (not neural) | — | — |
| Metadata lookup by DOI | done | Browser capture enrichment, plus desktop `+ Add` and `scholara add --identifier`/`--doi` resolving via CrossRef with OpenAlex fallback; duplicates refused; offline/404 adds nothing | — | — |
| Metadata lookup by arXiv ID | done | Browser capture enrichment, plus desktop/CLI add-by-identifier resolving through the arXiv API, with the arXiv PDF attached | — | — |
| Metadata lookup by ISBN / PMID | done | ISBN-10/13 checksum-validated and normalised to ISBN-13, resolved via Open Library with Google Books fallback; PMID via PubMed E-utilities. Desktop + CLI | — | — |
| Retrieve metadata for a dropped PDF / find an available PDF | done | Identifier add auto-downloads a legal OA PDF (arXiv/Unpaywall/OpenAlex, magic-byte + size validation); `scholara add --pdf` / desktop Add-a-PDF identifies a dropped PDF from its first pages (DOI/arXiv/ISBN/title), resolves, dedupes onto the existing record, attaches + indexes, and keeps a stub with the file when identification fails. No OCR, no drag-and-drop yet | — | — |
| Browser connector capture (rich metadata + PDF, choose collection/tags) | done | MV3 popup harvests the page's embedded metadata (`citation_*`, Dublin Core, JSON-LD, OpenGraph, COinS) and sends it to the connector, which maps it onto the rich fields, enriches only missing fields from CrossRef/arXiv/OpenAlex/PubMed, downloads the advertised `citation_pdf_url` through the validated attach path (`%PDF-` + size cap; failure never loses the save), and files duplicate saves onto the existing record. Popup has a collection picker and tag picker over authenticated `GET /v1/collections` / `GET /v1/tags` | — | — |
| Site translators (hundreds of sites) | partial (generic, clean-room) | No per-site translator corpus and none planned from Zotero's (clean-room rule). Instead: generic embedded-metadata extractors (`citation_*` > JSON-LD > Dublin Core > COinS > OpenGraph in `scholara_ingest::embedded`) plus three hand-written URL rules (arXiv abs/pdf, PubMed, doi.org). Pages embedding no standard metadata save as title + URL only — site-specific extraction for such pages is still missing | H | L |
| Export BibLaTeX | done | `scholara-bib` exporter with stable cite keys; used by MCP, the connector export endpoint, and the inspector's Copy BibLaTeX | — | — |
| Export BibTeX | done | `export_bibtex` in `scholara-bib`, CLI `scholara export --format bibtex`; carries the rich fields | — | — |
| Export RIS | done | `export_ris` in `scholara-bib`, CLI `scholara export --format ris`; carries the rich fields | — | — |
| Export CSL-JSON | done | `export_csl_json` in `scholara-bib`, CLI `scholara export --format csl-json`; carries the rich fields. This is data export, not citation-style rendering | — | — |
| Export CSV | done | `export_csv` in `scholara-bib`, CLI `scholara export --format csv`; carries the rich fields | — | — |
| Citation styles / CSL rendering (thousands of styles, bibliography generation) | partial (common styles done) | Hand-written APA 7, MLA 9, Chicago author-date, IEEE and Vancouver formatters in `scholara-bib` (`cite.rs`, no vendored CSL corpus): in-text + bibliography, plain text and HTML, alphabetical vs numbered ordering. No general CSL engine, so the thousands of other styles (and journal-specific variants) are still missing | M | L |
| Cite-while-you-write (Word/LibreOffice/Google Docs plugins, live citations) | missing | No word-processor add-in and no live/refreshable citations. Substitutes: inspector Copy citation / Copy bibliography (five styles), `scholara cite` / `scholara bibliography`, MCP `format_citation`, Copy BibLaTeX and the export formats. Plan: [Roadmap](#cite-while-you-write-word--libreoffice--google-docs-36) | H | L |
| Quick Copy / drag citations, formatted bibliography copy | partial | Inspector style picker (APA/MLA/Chicago/IEEE/Vancouver) with Copy citation and Copy bibliography buttons, plus Copy BibLaTeX; no drag-out citations or multi-select quick copy yet | M | M |
| Sync: own account/cloud | missing (by design) | Local-first; there is no hosted service or account | M | L |
| Sync: WebDAV | done | WebDAV transport with https-only remotes (`scholara-sync`) — carries the op log plus attachment blobs in a `blobs/` collection (hash-verified, 100 MiB cap); desktop Sync dialog picker with URL/username, session-only password (never in plain settings; no OS keyring yet) and Test connection | — | — |
| Sync: S3/R2 object storage | done | Hand-written SigV4, path-style PUT/GET/HEAD/LIST (`scholara-sync::s3`), ops + hash-verified blobs under a bucket prefix, keys from the environment only, `scholara sync --transport s3`; no desktop form yet, live buckets untested (mock-server tests) | — | — |
| Sync: file/folder/Git group transports | done (beyond Zotero) | Folder and Git transports with `ops/` batches and a content-addressed `blobs/` area for attachment files, `group init`/`group status` CLI, sync dialog in the UI; the single-file exchange carries attachment rows only (shown not-downloaded) | — | — |
| Attachment file sync | done | Attachment rows sync as op-log entities (link/rename/unlink, size/MIME, tombstones, one-time backfill); bytes travel in `blobs/` on folder/Git/WebDAV/S3, deduplicated and BLAKE3-verified on receipt, 100 MiB cap, not-downloaded state until fetched; single-file transport is rows-only by design | — | — |
| Notes/annotations/favorites sync | done | Favorites, reading status/priority, notes and annotations (create/edit/delete with tombstones, whole-value HLC last-writer-wins, one-time backfill of pre-sync libraries) sync through the op log (issue #33); feed settings still have no op-log entity | — | — |
| Groups/sharing (roles, permissions, public/private, member management) | partial | A "group" is a shared op-log location; there is no identity, roles, permissions, or revocation — anyone with access to the repo or folder can write | M | L |
| RSS feeds (subscribe, read/unread, save to library) | done (manual refresh) | RSS 2.0/Atom parser, sidebar + CLI subscriptions, entries saved unread into a feed collection with entry/duplicate dedupe; no background polling or separate feed inbox | — | — |
| Retraction alerts | done (manual check) | CrossRef `updated-by` check per paper or DOI sweep, retracted flag/note/checked-at cached locally, Retracted sidebar, card + inspector warnings, CLI; no background scheduler | — | — |
| Reading status (to-read/read, read position) | done | Unread/reading/read + priority 0-3, priority-ordered Reading Queue sidebar/CLI, card badges, inspector controls, remembered PDF page; status+priority sync as one LWW pair, last-read page stays device-local by design | — | — |
| Attachments: stored files | done | BLAKE3 content-addressed blob store with deduplication, attach via UI/IPC, open in the reader | — | — |
| Attachments: linked files / linked URLs, rename-from-metadata, show in folder | missing | Attachments hold only a blob hash and filename; no path or link column | M | S–M |
| Import from Zotero | done (standalone notes/attachments skipped) | Items, creators, tags, the collection tree, child notes, PDF annotations (text/comment/colour/page/rects), attachment rows + files (syncable), and rich fields (journal, volume, pages, publisher, ISBN/ISSN, edition) come across; standalone notes and parent-less attachments have no home in the model and are reported as skipped | — | — |
| Import BibTeX/BibLaTeX | done | `import_bibtex` in `scholara-bib`, CLI `scholara import file.bib`; rich fields kept | — | — |
| Import RIS | done | `import_ris` in `scholara-bib`, CLI `scholara import file.ris`; rich fields kept (SN carries ISBN or ISSN, not both) | — | — |
| Import CSL-JSON / CSV | done | `import_csl_json` / `import_csv` in `scholara-bib`, CLI `scholara import file.json\|file.csv`; round-trips own exports, header/field variants, malformed rows reported not fatal, duplicates skipped by DOI/ISBN/title. No Mendeley/EndNote-native importers | — | — |
| Rich item fields (journal, volume, pages, publisher, ISBN, ISSN, edition…) | done | Model + migrated schema + inspector DETAILS + Edit form/`scholara edit` with validation + all importers/exporters + Zotero import | — | — |
| API (web API / local HTTP API) | partial | Local connector HTTP API (save with embedded-metadata capture + PDF attach, collections/tags picker reads, search/get/delete/export/events) with bearer auth; no notes endpoints and no hosted API | M | M |
| MCP server | done (beyond Zotero) | 12 tools over stdio on `rmcp` 2.1 (MCP `2025-11-25`), including real chunks + `search_full_text`, rich-metadata `add_paper`, `get_item`/`get_paper` with related/attachments/annotations summary, and `get_citation_graph`/`citation_graph` over related-item + duplicate-group edges (no extracted reference lists are stored, so no bibliographic citation edges); caveat: no Streamable HTTP transport | — | — |
| Plugins/extensions | missing | No plugin API or loader (the QuickJS translator shell is internal, not a plugin system). Plan: [Roadmap](#plugins--extensions) | M | L |
| Mobile apps (iOS/Android) | partial | Native Android (Java) and iOS (SwiftUI, unsigned simulator build) apps sharing the mobile v3 UI (`docs/MOBILE_UI.md`): empty-first-launch local library, add-by-identifier metadata fetch, BibTeX/RIS import, trash/undo, backup zip, custom themes, update checks. Not yet: group sync, feeds, PDF attachment storage, Rust core on iOS, signed iPhone build. Plan: [Roadmap](#mobile-apps-iosandroid) | H | L |
| Web library | partial | The connector serves a small local web shell (list/search/tags/add); it is not a hosted library and has no PDF, notes, or collections UI | M | M |
| Accessibility (screen reader, keyboard) | partial | Command palette and keyboard zoom; no screen-reader wiring verified in the UI code and no documented keyboard map beyond palette/zoom | M | M |
| Localisation (UI languages, citation locales) | missing | All strings are hard-coded English; no i18n files. Plan: [Roadmap](#localisation-i18n) | M | M |
| Dark mode / themes | done | Midnight, Parchment, and Ink schemes, remembered per device | — | — |
| Command palette | done (beyond Zotero) | Cmd/Ctrl-K; papers searched across the whole live library in the database (title/authors/tags, ≤50 rows, debounced), commands filtered on the same query | — | — |
| Semantic/similarity search | partial (beyond Zotero) | CLI `search --semantic` ranks title+abstract by hashed-embedding cosine with a scan cap; it matches shared words, not meaning, and is not in the UI or MCP. Neural plan (#10): [Roadmap](#neural-embeddings-10) | M | S–M |
| Auto-update | done | Shared checker in scholara-core for desktop (AppImage/Windows/macOS) + CLI (`scholara update [--check] [--yes]`): GitHub Releases, alpha channel, once-a-day auto-check (on by default, toggle in Settings), banner Update now/Later/Turn off, verified downloads, replace-in-place with backup for AppImage/CLI, never silent (docs/UPDATES.md) | — | — |

## What `scholara-ai` really does

Despite the name, this crate contains **no LLM, no chat, no
summarisation, and no neural model**. It is deterministic local
retrieval plumbing:

- a sentence/paragraph-aware text chunker with byte offsets and overlap;
- a 384-dimension int8 **feature-hashed token** embedding — it matches
  shared words, not meaning, so a paraphrase with no shared words is
  not found;
- cosine similarity, reciprocal-rank fusion, and a hybrid search
  (BM25 full-text plus vector nearest neighbours) over indexed PDF
  chunks;
- a bounded LRU bitmap cache used by the PDF renderer.

Real consumers today are PDF indexing/passage search (desktop, CLI
and MCP), the CLI `--semantic` ranking (title+abstract, recomputed
per query), and the PDF tile cache.

## Where contributors can help

Roughly in order of user impact per unit of effort. Anything here is a
reasonable first or second PR if you keep it small, tested, and wired
end to end; see [CONTRIBUTING.md](../CONTRIBUTING.md) before you start,
including the star requirement for merging.

### Good first areas (small, self-contained)

- **Notes from annotations** (M, S–M): turn a paper's highlights into a
  note. The annotation list already exists in the PDF pane.
- **Standalone notes** (L, S–M): allow notes that are not attached to
  an item.

### Bigger, high-impact work

- **Feed-settings sync** (M, S): feeds are still local-only; an
  op-log entity like notes/annotations would let a group share
  subscriptions (entries themselves should stay per-device).
- **General CSL rendering and cite-while-you-write** (H, L): the
  five common styles are hand-written in `scholara-bib`; the
  remaining piece is a general CSL engine for the thousands of other
  styles (likely evaluating an existing Rust CSL engine) and a
  Word/LibreOffice/Google Docs plugin with live citations.
- **Site translators beyond embedded metadata, plugins, mobile,
  localisation** (M–H, M–L each): generic clean-room capture
  (citation meta tags, Dublin Core, JSON-LD, OpenGraph, COinS, plus
  arXiv/PubMed/doi.org URL rules) has landed; per-site extraction for
  pages that embed no standard metadata, and the rest, are genuinely
  missing. Translators must stay clean-room — never Zotero's
  translator corpus.

### Strengths worth building on

Scholara already does a few things Zotero does not, and they are good
places to differentiate rather than imitate:

- **Git-backed group libraries** — the op-log lives in a repository as
  ordinary files, so groups get history, blame, and pull-request review.
  Attachment and annotation sync would complete it.
- **An MCP-native library** — agents can search, retrieve grounded
  PDF passages and cite your library today; annotation export and a
  extracted reference lists would make its graph bibliographic; today
  the graph edges are related-item links and duplicate groups.
- **Local-first with no account**, a command palette, and themes —
  shipped positioning, not roadmap.

## Roadmap plans (not built — no code behind these yet)

Concrete next steps for the large missing pieces, in the open so a
contributor can pick one up and a reader can tell plan from product.
Nothing in this section exists today unless it says so; each plan
names its first slice, its acceptance check, and the decision that
has to be made before code starts.

### Neural embeddings (#10)

Today: 384-dimension int8 feature-hashed token embeddings
(`scholara_ai::embed`), stored in a sqlite-vec `int8[384]` cosine
table, fused with BM25. Shared words match; paraphrases do not.

Plan:

1. **Seam first, model second.** Introduce an `Embedder` trait in
   `scholara-ai` with the hashed embedder as the always-available
   implementation, and version the stored vectors (model id +
   dimension alongside `chunks_vec`, or a successor table) so two
   embedders' vectors are never compared with each other. Reindexing
   is a background job over stored chunk text; the hashed vectors
   stay valid until the new ones land.
2. **Evaluate before adopting.** Candidates are small sentence
   encoders whose output can be quantised to int8[384] (keeping the
   existing vec table shape) — e.g. a MiniLM-class 384-dimension
   model — run through a Rust inference runtime. The evaluation must
   measure, on the record: model + runtime download size, added
   binary size, peak RSS while indexing, latency per chunk on a
   modest laptop CPU, and licence. Scholara's RAM/binary budgets
   (AGENTS.md §3.4) are the gate, not an afterthought.
3. **Opt-in download, never silent.** The model is fetched only when
   the user enables semantic search, with size and source shown;
   offline installs keep the hashed embedder and lose nothing else.
4. **Acceptance:** a fixed paraphrase test set (queries sharing no
   content words with their target passages) where the neural
   embedder must beat the hashed baseline by a stated margin, plus
   the existing exact-term tests still passing through the hybrid
   fusion. Until that measurement exists, no "semantic" claim beyond
   today's wording.

Decision needed: runtime + model (size/licence/RSS trade-off), and
whether the model ships in the AppImage or downloads on first use.

### Plugins / extensions

Today: no plugin API or loader. The `rquickjs` shell in
`scholara-ingest::translators` is an internal runtime for future
site translators, not a plugin system, and ships no site rules.

Plan:

1. **Pick the extension points by demand, not by symmetry.** The
   plausible first three are site translators (capture), metadata
   resolvers, and exporters — all data-in/data-out, none needing UI
   access. A general UI plugin API is explicitly out of the first
   slice.
2. **Smallest slice:** JavaScript translator plugins on the existing
   QuickJS runtime, with a manifest (name, version, URL patterns,
   requested capabilities), a capability-limited host API (fetch an
   allowlisted URL, return embedded-metadata-shaped JSON; no
   filesystem, no library writes — the connector validates and saves,
   exactly as browser capture does today), CPU/time limits, and a
   per-plugin enable/disable switch. Clean-room rule applies:
   plugins are written against Scholara's documented API, never
   ported from Zotero's translator corpus.
3. **Trust model before distribution.** Local folder install first
   (user explicitly places the file), with the manifest's
   capabilities shown before first run. A registry, signing and
   auto-update are later, separate decisions.
4. **Acceptance:** one example translator plugin in-tree with tests
   against a fake page fixture, a hostile-plugin test (infinite
   loop, oversized output, disallowed fetch) that fails closed, and
   capture through it landing in the library end to end.

Decision needed: JS-on-QuickJS vs WASM vs out-of-process (MCP-style)
as the long-term runtime; the first slice should not foreclose the
others.

### Mobile apps (iOS/Android)

Today: desktop Linux AppImage; CLI/daemon/MCP on Windows/macOS; and
native Android/iOS apps with the mobile v3 UI (`docs/MOBILE_UI.md`)
over phone-local stores. The library core (`scholara-models/-db/-sync/-core`)
is plain Rust over SQLite, and group sync already moves the op log
plus hash-verified blobs over folder/Git/WebDAV/S3 — that transport
is the mobile story, not a hosted account.

Plan:

1. **Portability audit of the core crates** for `aarch64` mobile
   targets: what assumes a daemon socket (`interprocess`), a
   filesystem layout, or PDFium. The pure-Rust PDF text fallback
   (#18) removes the PDFium blocker for reading/searching; rendered
   pages on mobile need either a platform PDF renderer behind the
   same `PdfBackend` trait or the rasterizer plan below.
2. **Read-first companion slice:** sync a library down over
   WebDAV/S3, browse/search/read text offline, queue captures and
   reading-state changes as op-log entries to push back. No
   background-sync promises the OS will not keep; sync is explicit
   and resumable.
3. **UI decision with evidence:** gpui-pre ships iOS platform code,
   but whether the pinned snapshot can carry a real app (text input,
   accessibility, store review) is unproven — spike it against a
   thin native shell over the core crates before committing.
4. **Acceptance:** the same library opened on desktop and phone,
   an item added on one appearing on the other through an existing
   transport, with blob hash verification intact.

Decisions/blockers: Apple/Google developer accounts and signing,
store policies for a local-first sync app, and the UI-runtime spike
result.

### Localisation (i18n)

Today: every UI string is hard-coded English; there are no locale
files, and citation rendering is English-locale only.

Plan:

1. **Catalogue extraction:** move desktop strings behind a message
   catalogue (evaluate a Rust i18n crate such as Fluent bindings
   against binary-size and plural/gender handling), with English as
   the source locale and a pseudo-locale build that makes
   un-extracted strings and layout overflow visible in tests.
2. **Formatting, not just translation:** dates, numbers and list
   joining go through locale-aware formatting; citation locales are
   a separate axis (they belong with the CSL work, not the UI
   catalogue).
3. **Layout proof:** one RTL pseudo-locale pass over the three-pane
   shell and dialogs in the headless GPUI tests (#15) before any
   real RTL locale is promised.
4. **Acceptance:** pseudo-locale test green, one complete community
   locale shipped end to end (including installer/store text), and
   a contributor guide for adding the next.

Decision needed: catalogue format/runtime, and which locales have a
maintainer — unmaintained translations are worse than English.

### Cite-while-you-write: Word / LibreOffice / Google Docs (#36)

Today: no word-processor plugin. Substitutes are Copy
citation/bibliography (five hand-written styles), `scholara cite`,
MCP `format_citation`, and the export formats. Citations pasted
today are plain text: they do not refresh when the library or style
changes.

Plan:

1. **Connector endpoints first** (useful to every host): search,
   formatted citation and bibliography by item id + style over the
   existing authenticated localhost connector, returning a stable
   field payload (item ids, style, locator) that a document can
   store and later re-render. Refresh semantics are defined here,
   once, not per host.
2. **LibreOffice first slice:** an extension (UNO) that inserts a
   citation as a reference mark carrying that payload, plus a
   bibliography section, and refreshes both from the connector.
   LibreOffice is cross-platform, scriptable without a store, and
   its document model exposes the fields needed — the cheapest
   honest end-to-end proof.
3. **Word second, with eyes open:** an Office.js task pane must
   talk HTTPS, which fights a localhost daemon (certificate trust
   on the user's machine is the known hard part; Zotero solves it
   with a native plugin). Evaluate task-pane + local HTTPS helper
   vs a native COM/VSTO-style plugin (Windows-only, signing and
   store costs) before writing either.
4. **Google Docs last:** Apps Script cannot reach localhost, so it
   needs a relay — which conflicts with local-first/no-account.
   Only revisit if a user-controlled relay design exists.
5. **Acceptance:** insert → change style → refresh → bibliography
   updates, in a real document, with the library offline degrading
   to the last rendered text rather than corrupting fields. A
   general CSL engine (thousands of styles) is a prerequisite for
   parity claims and is tracked separately in the matrix.

Decisions needed: first host confirmation, field-payload format
versioning, and (for Word) the localhost-HTTPS approach.

### Pure-Rust PDF rasterizer (#18, remainder)

Today: text extraction fallback shipped (see Recently landed);
rendering still requires PDFium.

Plan: evaluate pure-Rust renderers behind the existing `PdfBackend`
trait against a fixed corpus (the fake PDFs in `scholara-pdf` tests
plus real-world producers), measuring binary size, peak RSS per
page at reader zooms, font/colour/transparency correctness, and
licence. Fonts and colour spaces are where such renderers usually
fail the budget; a renderer that cannot beat "install PDFium" on
size or reliability does not ship. Acceptance is the reader opening
the corpus with `SCHOLARA_PDF_BACKEND=pure` and rendering pages
indistinguishable for reading purposes, with the 32 MB tile cache
unchanged. Until then the text-only fallback is the honest state,
and the reader says so.

## Sources

Zotero's feature set was taken from its own pages:

- https://www.zotero.org/ — collect/organize/cite/sync/collaborate
  overview, citation styles, supported platforms.
- https://www.zotero.org/blog/zotero-6/ — built-in PDF reader,
  highlights and notes, annotation sync, inserting notes into
  Word/LibreOffice/Google Docs.
- https://www.zotero.org/support/dev/data_formats — BibLaTeX, BibTeX,
  CSL JSON, RIS, and other bibliographic formats.
- https://www.zotero.org/support/preferences/search — full-text
  indexing over PDF/EPUB/HTML/plain text and search modes.
- https://www.zotero.org/blog/category/features/ — connector and
  import/export feature announcements.

University library guides were used only as secondary corroboration
where they restate Zotero's own documentation (collections, coloured
tags, saved searches, related items, duplicate merge, special
collections such as Trash, RSS feeds, retraction flagging, WebDAV file
sync, group libraries, word-processor plugins, mobile and web
libraries).

## Scholara evidence index

Where to look in this repository to check a row above:

- Schema, delete/trash/restore, search, duplicates, notes/annotations:
  `crates/scholara-db/src/lib.rs`.
- Item model, filters, note/annotation shapes:
  `crates/scholara-models/src/lib.rs`.
- IPC methods (`library.*`, including trash/restore/permanent delete):
  `crates/scholara-ipc/src/lib.rs`.
- CLI subcommands (including `export`/`import`):
  `crates/scholara-cli/src/main.rs`.
- Bibliography export/import and its model-field limits:
  `crates/scholara-bib/src/lib.rs`, `export.rs`, `import.rs`.
- Metadata resolvers, Zotero import, translator runtime shell:
  `crates/scholara-ingest/src/`.
- Connector API, DOI/arXiv enrichment, extension popup, web shell:
  `crates/scholara-connector/`.
- Sync transports: `crates/scholara-sync/src/transport.rs`.
- Desktop UI (sidebar, duplicates, notes, PDF reader, palette,
  settings, updater): `crates/scholara-ui/src/`.
- MCP tools, including the related/duplicate citation graph:
  `crates/scholara-mcp/src/lib.rs`.
- Specs under `docs/specs/` describe goals, some of which are not in
  code yet; where a spec and this file disagree about what exists,
  trust the code and fix whichever document is wrong.
