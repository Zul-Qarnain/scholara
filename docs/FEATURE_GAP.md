# Feature gap: Scholara compared with Zotero

This is an honest map of where Scholara stands next to
[Zotero](https://www.zotero.org/), the reference manager most people will
compare it with. It exists so contributors can see what is real, what is
half-built, and where help would matter most — without having to reverse
engineer the codebase first. If a row here disagrees with the code, the
code wins and this file has a bug; please fix it in your PR.

- Last audited: 2026-12-29, against Scholara `0.1.0-alpha.3`; updated
  2026-12-30 for the rich-fields + add-by-identifier work released in
  `0.1.0-alpha.4`, listed under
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

## Recently landed in 0.1.0-alpha.3 and alpha.4

These were gaps in the audit and have since been implemented and
released; see the [changelog](../CHANGELOG.md).

### In 0.1.0-alpha.4

- **Rich item fields.** Container (journal/proceedings/series), volume,
  issue, pages, publisher, ISBN, ISSN, edition, arXiv ID and PMID are
  now in the model and schema (existing libraries migrate in place),
  shown in the inspector DETAILS section, carried by BibLaTeX/BibTeX/
  RIS/CSL-JSON/CSV export and BibTeX/RIS import, and kept on Zotero
  import. Inspector editing of these fields is not wired yet.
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
  status line and CLI JSON. Identifying metadata from a dropped PDF
  is still missing.

- **Trash, restore, permanent delete.** Deleting an item now only
  tombstones it — tags, creators, and collection memberships are kept —
  and the daemon exposes `library.trash`, `library.restore`, and
  `library.delete_permanent` over IPC, with delete/restore/purge
  operations travelling through group sync. Trash view in the desktop sidebar with restore and confirmed
  permanent delete, plus CLI `trash`, `restore`, `delete-permanent`. There is no
  bulk "empty trash" and no automatic purge of old trashed items.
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
   BibLaTeX/BibTeX/RIS/CSL-JSON/CSV export, BibTeX/RIS import, trash with
   restore, group sync over file/folder/Git/WebDAV, an MCP server
   (8 tools), a browser extension with DOI/arXiv enrichment, a small
   local web shell, a command palette, and themes.
2. **Several subsystems are built but not wired up** — the biggest single
   pattern in this audit:
   - PDF full-text chunking, embedding, and hybrid search: the tables
     (`chunks`, `chunks_fts`, `chunks_vec`), the chunker/embedder in
     `scholara-ai`, and the database inserters and search queries all
     exist and are unit-tested, but nothing in production ever indexes a
     PDF, so there is no full-text search inside PDFs and the MCP
     `get_paper_chunks` tool returns an empty list for real libraries.
   - Site translators: `scholara-ingest` has a lazy JavaScript runtime
     shell with smoke tests, but no translator format and no site
     extractors. The extension reads two citation meta tags; that is all.
   - The `tags.color` column exists in the schema; nothing reads or
     writes it, so coloured tags are not a feature yet.
   - The MCP `get_citation_graph` tool is a stub in effect: it checks
     the item exists and returns a single node with no edges.
3. **Sync only carries items and collections.** Notes, annotations,
   favorites, and attachment files are stored locally but never enter
   the operation log, so they silently do not travel through group sync.
   The README discloses attachments; notes, annotations, and favorites
   are the same story.
4. **Item metadata is barely editable.** The desktop has an
   add-by-identifier dialog and a manual add form, but no editor for
   title, authors, year, rich fields, tags, or collection membership;
   tags can be filtered by but not added, removed, or renamed in the
   UI. Collections render as a flat list even though a parent
   collection can be stored (the CLI accepts `--parent`), and the
   Zotero importer flattens the collection tree on the way in.

## Matrix

| Zotero feature | Scholara status | Evidence (crate/file) | Impact | Effort |
|---|---|---|---|---|
| Collections (multi-membership, rename/delete, counts) | done | `item_collections` many-to-many; sidebar create/rename/delete with counts (`scholara-ui`, `scholara-db`) | — | — |
| Subcollections (tree UI, create under parent, recursive view) | partial | `collections.parent_id` and CLI `collection --parent` exist; sidebar renders flat with no indent or create-child action; Zotero importer flattens the tree | M | S–M |
| Tags (add/remove/rename/delete, multi-tag filter, auto-tags) | partial | `tags`/`item_tags` with filter-by-one-tag plus search; no UI/CLI/IPC path to add, remove, or rename a tag outside whole-item upsert and import; single-tag filter only | H | M |
| Coloured tags (assign colour, number-key toggle, dots in list) | partial (schema only) | `tags.color` column is never read or written; list pills use one theme colour | M | S |
| Saved searches (smart collections) | done | `saved_searches` table + op-log sync, sidebar section with live counts/results, create/edit/delete dialog, `scholara saved-search` CLI (`scholara-db`, `scholara-ui`) | — | — |
| Advanced search (field conditions, any/all, date ranges) | partial | Saved-search conditions cover title/creator/tag/collection/type/year/DOI/container/publisher/abstract/favorite/unfiled/has-PDF/reading-status/priority/retracted with contains/is/is-not/starts-with/greater/less/empty operators and match-all/any; no date-added ranges or nested groups, and the global search box is still substring + single filters | M | M |
| Related items (manual bidirectional links) | missing | No relation table, model, or UI | M | M |
| Duplicate detection | done (basic) | Grouping by DOI, then ISBN, then normalised title; Duplicates dialog in the UI; identifier add also checks arXiv/PMID before inserting. No author/year comparison | — | — |
| Duplicate merge (keep fields/tags/collections/notes/attachments) | done | Duplicates dialog "Merge all into the first record" + `scholara merge <keep> <drop>` + `library.duplicates.merge` IPC: missing fields filled, tags/collections unioned, notes/annotations/attachments moved, duplicate trashed (restorable). Child moves are local-only until notes/attachments sync | — | — |
| Trash (view, restore, empty, auto-purge) | done | Delete tombstones the item and keeps its tags/creators/collections; `library.trash` / `library.restore` / `library.delete_permanent` IPC with synced delete/restore/purge ops. No bulk empty-trash, no auto-purge | — | — |
| Child notes (rich text, multiple per item, searchable) | partial | `notes` table and an inspector editor, but the UI edits only the first note; plain text/Markdown body, no rich text; notes are not covered by search and do not sync | M | M |
| Standalone notes | missing | `notes.item_id` is `NOT NULL`; a note item type exists but there is no standalone-note workflow | L | S–M |
| Notes from annotations (extract highlights with citations) | missing | Annotations are listed in the PDF pane; there is no extract-to-note action | M | S–M |
| PDF reader (tabs, zoom, page jump, outline, find-in-PDF, reading position) | partial | PDFium reader in the centre pane with zoom steps, page navigation/jump, and a tile cache (`scholara-ui/src/pdf.rs`, `scholara-pdf`); no tabs, outline/TOC, in-PDF find UI, or remembered page | H | M |
| EPUB / web-snapshot reader | missing | PDF only; attachments are assumed to be PDFs | L | L |
| Annotations/highlights (colours, comments, underline/note/area/ink, tags, sidebar) | partial | Line-based highlights saved in one fixed colour with a list in the PDF pane; the annotation model has colour/note fields, but the UI sets an empty note and one colour, with no underline/area/ink, no edit/delete UI, and no sync | H | M |
| Full-text search inside PDFs | partial (unwired) | `chunks_fts` and the chunk search queries exist, but no indexing pipeline ever fills them and library search never looks at chunks | H | M |
| Metadata lookup by DOI | done | Browser capture enrichment, plus desktop `+ Add` and `scholara add --identifier`/`--doi` resolving via CrossRef with OpenAlex fallback; duplicates refused; offline/404 adds nothing | — | — |
| Metadata lookup by arXiv ID | done | Browser capture enrichment, plus desktop/CLI add-by-identifier resolving through the arXiv API, with the arXiv PDF attached | — | — |
| Metadata lookup by ISBN / PMID | done | ISBN-10/13 checksum-validated and normalised to ISBN-13, resolved via Open Library with Google Books fallback; PMID via PubMed E-utilities. Desktop + CLI | — | — |
| Retrieve metadata for a dropped PDF / find an available PDF | partial | Identifier add auto-downloads a legal OA PDF (arXiv/Unpaywall/OpenAlex, magic-byte + size validation). Attaching a dropped PDF still stores bytes only; no identification from PDF text | M | M |
| Browser connector capture (rich metadata + PDF, choose collection/tags) | partial | MV3 popup sends the page title/URL plus `citation_doi`/`citation_arxiv_id` identifiers, and the connector enriches missing fields from CrossRef/arXiv; still no PDF capture and no collection/tag picker | H | M |
| Site translators (hundreds of sites) | missing (runtime stub) | Only a lazy JavaScript runtime shell in `scholara-ingest`; the clean-room rule also bars shipping Zotero's translator corpus, so this needs our own extractors (embedded metadata such as citation meta tags, JSON-LD, COinS) | H | L |
| Export BibLaTeX | done | `scholara-bib` exporter with stable cite keys; used by MCP, the connector export endpoint, and the inspector's Copy BibLaTeX | — | — |
| Export BibTeX | done | `export_bibtex` in `scholara-bib`, CLI `scholara export --format bibtex`; carries the rich fields | — | — |
| Export RIS | done | `export_ris` in `scholara-bib`, CLI `scholara export --format ris`; carries the rich fields | — | — |
| Export CSL-JSON | done | `export_csl_json` in `scholara-bib`, CLI `scholara export --format csl-json`; carries the rich fields. This is data export, not citation-style rendering | — | — |
| Export CSV | done | `export_csv` in `scholara-bib`, CLI `scholara export --format csv`; carries the rich fields | — | — |
| Citation styles / CSL rendering (thousands of styles, bibliography generation) | missing | No style engine; exporting CSL-JSON data is not the same as rendering a formatted bibliography in APA, Chicago, etc. | H | L |
| Cite-while-you-write (Word/LibreOffice/Google Docs plugins, live citations) | missing | No word-processor add-in. Copy BibLaTeX, the export formats, and the MCP export tool are the current substitutes | H | L |
| Quick Copy / drag citations, formatted bibliography copy | partial | Copy BibLaTeX button in the inspector only; no formatted (APA etc.) copy, which needs the CSL row above | M | M |
| Sync: own account/cloud | missing (by design) | Local-first; there is no hosted service or account | M | L |
| Sync: WebDAV | done (op-log) | WebDAV transport with https-only remotes and environment-variable credentials (`scholara-sync`) — but it carries items/collections only, no attachment bytes | — | — |
| Sync: S3/R2 object storage | missing | The transport trait is ready for it; no implementation yet | M | M |
| Sync: file/folder/Git group transports | done (beyond Zotero) | Folder and Git transports with `ops/` batches, `group init`/`group status` CLI, sync dialog in the UI | — | — |
| Attachment file sync | missing | Attachment blobs never enter the op-log or any transport | H | M–L |
| Notes/annotations/favorites sync | missing | No op-log entities for them (see point 3 above) | H | M |
| Groups/sharing (roles, permissions, public/private, member management) | partial | A "group" is a shared op-log location; there is no identity, roles, permissions, or revocation — anyone with access to the repo or folder can write | M | L |
| RSS feeds (subscribe, read/unread, save to library) | missing | No feed code | M | M |
| Retraction alerts | missing | No retraction check or flag anywhere | M | M |
| Reading status (to-read/read, read position) | partial | Favorites (star) and tags-as-workflow only; no status field and no remembered page | M | S |
| Attachments: stored files | done | BLAKE3 content-addressed blob store with deduplication, attach via UI/IPC, open in the reader | — | — |
| Attachments: linked files / linked URLs, rename-from-metadata, show in folder | missing | Attachments hold only a blob hash and filename; no path or link column | M | S–M |
| Import from Zotero | partial | Items, creators, tags, collections (flattened), PDF blobs, and rich fields (journal, volume, pages, publisher, ISBN/ISSN, edition) come across; notes and annotations are skipped | H | M |
| Import BibTeX/BibLaTeX | done | `import_bibtex` in `scholara-bib`, CLI `scholara import file.bib`; rich fields kept | — | — |
| Import RIS | done | `import_ris` in `scholara-bib`, CLI `scholara import file.ris`; rich fields kept (SN carries ISBN or ISSN, not both) | — | — |
| Import other (Mendeley/EndNote/CSL-JSON/CSV) | missing | No importers for these yet; CSL-JSON and CSV are export-only today | L | M |
| Rich item fields (journal, volume, pages, publisher, ISBN, ISSN, edition…) | done (display; no editor) | Model + migrated schema + inspector DETAILS + all importers/exporters + Zotero import. Editing rich fields in the UI is not wired yet | M | S–M |
| API (web API / local HTTP API) | partial | Local connector HTTP API (save/search/get/delete/export/events) with bearer auth; no collections/tags/notes endpoints and no hosted API | M | M |
| MCP server | done (beyond Zotero) | 8 tools over stdio on `rmcp` 2.1 (MCP `2025-11-25`); caveats: `get_citation_graph` is a stub, `get_paper_chunks` is empty until PDF indexing exists, `add_paper` is a title stub, no Streamable HTTP transport | — | — |
| Plugins/extensions | missing | No plugin API or loader | M | L |
| Mobile apps (iOS/Android) | missing | Desktop Linux AppImage; CLI/daemon/MCP on Windows/macOS; no mobile | H | L |
| Web library | partial | The connector serves a small local web shell (list/search/tags/add); it is not a hosted library and has no PDF, notes, or collections UI | M | M |
| Accessibility (screen reader, keyboard) | partial | Command palette and keyboard zoom; no screen-reader wiring verified in the UI code and no documented keyboard map beyond palette/zoom | M | M |
| Localisation (UI languages, citation locales) | missing | All strings are hard-coded English; no i18n files | M | M |
| Dark mode / themes | done | Midnight, Parchment, and Ink schemes, remembered per device | — | — |
| Command palette | done (beyond Zotero) | Cmd/Ctrl-K paper and command search | — | — |
| Semantic/similarity search | partial (beyond Zotero) | CLI `search --semantic` ranks title+abstract by hashed-embedding cosine with a scan cap; it matches shared words, not meaning, and is not in the UI or MCP | M | S–M |
| Auto-update | done | Desktop updater against GitHub Releases AppImages | — | — |

## What `scholara-ai` really does

Despite the name, this crate contains **no LLM, no chat, no
summarisation, and no neural model**. It is deterministic local
retrieval plumbing:

- a sentence/paragraph-aware text chunker with byte offsets and overlap;
- a 384-dimension int8 **feature-hashed token** embedding — it matches
  shared words, not meaning, so a paraphrase with no shared words is
  not found;
- cosine similarity, reciprocal-rank fusion, and a hybrid search
  (BM25 full-text plus vector nearest neighbours) that currently has
  no production caller;
- a bounded LRU bitmap cache used by the PDF renderer.

Real consumers today are the CLI `--semantic` ranking (title+abstract,
recomputed per query) and the PDF tile cache. Everything chunk- and
vector-related stays test-only until a PDF indexing pipeline is wired.

## Where contributors can help

Roughly in order of user impact per unit of effort. Anything here is a
reasonable first or second PR if you keep it small, tested, and wired
end to end; see [CONTRIBUTING.md](../CONTRIBUTING.md) before you start,
including the star requirement for merging.

### Good first areas (small, self-contained)

- **Coloured tags** (M impact, S effort): the `tags.color` column
  already exists. Wire it through the model, IPC, and list pills.
- **Reading status** (M, S): a to-read/reading/read field plus
  remembering the last PDF page. Small schema change, visible payoff.
- **Subcollection tree in the sidebar** (M, S–M): parent IDs are stored
  and the CLI can set them; the sidebar just renders flat. Indentation
  plus a "new subcollection" action closes most of the gap.
- **Notes from annotations** (M, S–M): turn a paper's highlights into a
  note. The annotation list already exists in the PDF pane.
- **Standalone notes** (L, S–M): allow notes that are not attached to
  an item.
- **CSL-JSON / CSV import** (L, M): export exists for both; importers
  would round-trip the interchange story. Pure functions over the item
  model, easy to test with clearly fake example data.

### Bigger, high-impact work

- **PDF indexing + full-text search** (H, M): wire attach/import →
  text extraction → chunk → embed → store, then add a search surface.
  The parts exist; this is mostly the missing pipeline, and it also
  makes the MCP `get_paper_chunks` tool return real data.
- **Tag management in the UI** (H, M): add/remove/rename tags and
  filter by more than one tag.
- **Inspector metadata editing** (M, S–M): edit title/authors/year and
  the rich fields in place instead of delete-and-re-add.
- **Notes/annotations/favorites/attachment sync** (H, M–L): new op-log
  entities and, for attachments, blob transport. Needs a design
  discussion first, especially around privacy of annotations in groups.
- **Citation styles (CSL rendering) and cite-while-you-write** (H, L):
  the largest missing piece for day-to-day writing. Likely starts with
  evaluating an existing Rust CSL engine.
- **Site translators, RSS feeds, retraction alerts, related items,
  plugins, mobile, localisation** (M–H, M–L each): all genuinely
  missing. Translators must be clean-room extractors built on embedded
  page metadata (citation meta tags, JSON-LD, COinS) — never Zotero's
  translator corpus.

### Strengths worth building on

Scholara already does a few things Zotero does not, and they are good
places to differentiate rather than imitate:

- **Git-backed group libraries** — the op-log lives in a repository as
  ordinary files, so groups get history, blame, and pull-request review.
  Attachment and notes sync would complete it.
- **An MCP-native library** — agents can search and cite your library
  today; real PDF chunks, annotations, and related items would make it
  considerably more powerful.
- **Local-first with no account**, a command palette, and themes —
  shipped positioning, not roadmap.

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
- MCP tools, including the stub citation graph:
  `crates/scholara-mcp/src/lib.rs`.
- Specs under `docs/specs/` describe goals, some of which are not in
  code yet; where a spec and this file disagree about what exists,
  trust the code and fix whichever document is wrong.
