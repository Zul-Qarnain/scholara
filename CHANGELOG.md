# Changelog

All notable changes to Scholara are documented here, following
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0-alpha.11] - 2027-01-01

### Fixed
- **Mobile backup and restore safety (Android + iOS).** Restore now
  validates the archive before touching the live library, swaps data
  atomically with rollback, keeps reachable safety copies, preserves
  notes in both directions, and reports the true paper count. A
  corrupt iOS library file is preserved aside instead of being
  silently replaced with an empty library.
- **Duplicate and cancellation handling.** Duplicate checks now use
  DOI, arXiv, ISBN-10/13 and PMID keys together, including trashed
  papers. Cancelling an identifier fetch really cancels it, and the
  offline save path rechecks duplicates.
- **Mobile state and layout.** Android keeps screen state across
  rotation, card titles stay readable at font scale 1.3, and
  edge-to-edge cutout, window background and navigation bar handling
  were hardened. iOS now follows Dynamic Type, keeps dialogs clear of
  the keyboard and Dynamic Island, and fixes selection, routing,
  search and undo state.
- **Collections on mobile.** Papers can be assigned to collections on
  Android and iOS, with rename and delete for collections and saved
  searches. Demo data, queue order, theme handling, import reports
  and Android/iOS behaviour were brought back into parity.
- **CI screenshot checks.** Android and iOS screenshot jobs now assert
  expected text and screen distinctness, so blank or wrong screens
  fail the build instead of passing silently.

### Known limits
- iOS is still an unsigned Simulator build. There is no IPA or
  TestFlight build.
- Mobile sync and PDF attachment storage are not wired yet. Backups
  are not encrypted.
- The Android black-edge code paths were fixed, but proof on a
  physical phone is still pending device details and a retest.
- Typed text in an Android dialog can still be lost on rotation,
  even though the screens themselves restore.

## [0.1.0-alpha.10] — 2027-01-01

### Fixed
- **Mobile black bars gone (Android + iOS).** The window is painted the
  theme colour edge-to-edge and the status/navigation bars are tinted
  to match (Midnight and Parchment alike), with the shell kept inside
  the safe area — no more black shade above the top bar or below the
  bottom navigation on a real phone.
- **Mobile navigation polish.** Drawer and bottom-nav icons, labels
  and alignment cleaned up; a Library pill makes "home" obvious, and
  Back from Queue/Trash/a collection/search returns to the Library
  before it exits.

### Added
- **Real add-by-identifier on mobile.** DOI / arXiv ID / ISBN / PMID
  now fetch real metadata on Android and iOS (Crossref, OpenAlex,
  arXiv, Open Library, PubMed — e.g. `10.48550/arXiv.1706.03762`
  resolves to *Attention Is All You Need*, Vaswani et al. 2017).
  Duplicates are blocked with a clear message instead of a second
  copy; the offline "save identifier only" path stays as an explicit
  fallback.
- **Select all / Deselect all everywhere.** Multi-select gains
  Select all + Deselect all on Android, iOS and desktop.
- **Automatic updates in every app.** Desktop, CLI, Android and iOS
  check GitHub Releases (once a day by default, toggle in Settings,
  manual "Check for updates" too) and ask before doing anything —
  never a silent install. Android downloads the APK, verifies its
  SHA-256 and hands it to the system installer; the Linux AppImage
  and CLI replace themselves in place with a backup kept; Windows
  and macOS get a verified download. `scholara update [--check]
  [--yes]` does the same from the terminal. The Settings row is
  redesigned with a download-badge icon, a real switch and a status
  line. Details: `docs/UPDATES.md`.

## [0.1.0-alpha.9] — 2027-01-01

### Added
- **Custom themes.** The three built-in schemes are now expressed in a
  shared headless theme model (`scholara-models::theme`: name, dark
  flag, one `#RRGGBB` per colour role), and the desktop Settings gain a
  custom-theme editor — create/edit/delete, hex fields with swatches
  and the GPUI colour picker, live preview, WCAG contrast warnings,
  import/export as JSON. Custom themes persist in `settings.json`
  (`custom_themes` + `active_custom_theme`, built-in fallback kept),
  and the CLI speaks the same file: `scholara theme
  list|apply|import|export|delete`. Format: `docs/THEMES.md`.
- **Backup and restore.** One `.zip` holding a `VACUUM INTO` database
  snapshot, the settings file, and every referenced attachment blob,
  with a versioned manifest (`docs/BACKUP.md`). `scholara backup
  <path>` and `scholara restore <path> --yes`, plus Settings → Backup
  in the desktop app. Restore validates the archive in staging
  (manifest, SQLite integrity, attachment hashes) and keeps
  timestamped safety copies of the library and settings it replaces;
  with a daemon running it routes through the daemon, which swaps its
  own connection — `--standalone` restore beside a live daemon is
  refused.
- **Multi-select delete.** Papers can be ticked in the library list
  and moved to the trash together (confirmation, per-paper results,
  Undo in the status line); `scholara delete <id> [<id>…]` and IPC
  `library.delete_many` do the same. Trash restore / permanent
  delete / empty-trash were already reachable and stay as they were.
### Changed
- **Mobile v3 (Android + iOS, identical layout/labels/tokens).** The
  phone UI no longer copies the desktop bar literally: hamburger +
  edge-swipe drawer with scrim, one-line ellipsised title, icon
  actions + overflow, bottom navigation with centre Add, safe-area
  insets (no black shade), 48dp/pt touch targets, tablet panes, and
  the logo tinted per theme (ink on Parchment). The library starts
  **empty** — example papers load only from the labelled Settings
  demo action — and is writable on-device (Android SQLite, iOS
  Codable `library.json`): delete to Trash, restore, permanent
  delete, empty trash, long-press multi-select, confirmation + Undo.
  Add manually, add-by-identifier local create, and BibTeX/RIS import
  work locally. New: single-file backup export/restore (zip with
  manifest, library payload and settings; safety copy before
  restore; restorable across Android/iOS) and custom themes (editor
  with all 18 roles, live preview, contrast warning, JSON
  import/export in the shared shape). Sync and identifier metadata
  fetching still say so in-app instead of faking success.

## [0.1.0-alpha.8] — 2027-01-01

### Added
- **Mobile apps with the desktop UI, same-to-same.** Android and iOS now
  show the identical interface as the desktop app — same top bar,
  sidebar sections, library cards, inspector, add-by-identifier dialog,
  command palette and Midnight/Parchment/Ink themes, stacked narrow
  (no bottom navigation, no platform redesign; see
  `docs/MOBILE_UI.md`). Android (`android/`, Java shell over the Rust
  core, read-only JNI queries for scopes/counts/details/palette) gains
  working search, sort, sidebar scopes, details with citation copy,
  notes, reading state, manual add and a functional theme switch;
  device-local state lives in SharedPreferences because the core is
  read-only on mobile. iOS (`ios/`, SwiftUI, no dependencies) mirrors
  every screen with the same seeded example library; CI builds it for
  the iOS Simulator (unsigned — no paid Apple account, no TestFlight)
  and screenshots every screen. Android CI likewise screenshots every
  screen on an x86_64 emulator; the APK now also carries an `x86_64`
  native library alongside `arm64-v8a`.
- The alpha.6/alpha.7 platform work below (Windows/macOS desktop
  packages, ARM64 Linux, Android/Termux CLI, first APK) ships in this
  changelog section; those releases predate the entry being written.

### Added
- **ARM64 headless builds.** Tagged releases now attach
  `scholara-<tag>-aarch64-unknown-linux-gnu.tar.gz` (Raspberry Pi, ARM
  servers/laptops; built + smoke-run on a native `ubuntu-24.04-arm`
  runner) and `scholara-<tag>-aarch64-linux-android.tar.gz`
  (Android/Termux: Bionic target, API 24+, cross-compiled with the NDK;
  a glibc build cannot exec on Android at all). Android builds use the
  pure-Rust PDF text fallback (pdfium-render has no Android bindings).
- **Android app (APK).** `Scholara-android-<tag>.apk`: a read-only
  library viewer (Java shell + the `scholara-android` Rust JNI bridge
  over `scholara-db`) for ARM64 Android. GPUI has no Android backend,
  so this is not the desktop UI — browse/search titles and read
  abstracts against the bundled example library; no editing, sync or
  import yet, debug-signed. Built by `.github/workflows/android.yml`.
- The `release` workflow now also runs on manual dispatch (build-only,
  publish stays tag-gated) so target changes are validated pre-tag.

### Added
- **Windows and macOS desktop packages.** Tagged releases now attach a
  portable Windows ZIP (`Scholara-<version>-windows-x64.zip`: desktop app,
  daemon, CLI/MCP and a bundled `pdfium.dll`, no installer) and macOS app
  bundles for Apple Silicon and Intel (`Scholara-<version>-macos-<arch>.zip`:
  ad-hoc-signed `Scholara.app` with sibling daemon and `libpdfium.dylib`,
  plus a `cli/` folder), built by new `windows-desktop`/`macos-desktop`
  jobs in the `desktop` workflow via `scripts/package-windows.ps1` and
  `scripts/package-macos.sh`. The `desktop` release job publishes all
  packages (AppImage + Windows + macOS) to the GitHub release.

### Fixed
- **Unified IPC socket resolution.** All socket defaults now route through
  `scholara_ipc::default_socket_path` (XDG_RUNTIME_DIR → user temp dir),
  and `scholara_ipc::is_listening` probes the real platform endpoint
  (Unix socket / Windows named pipe) instead of the old always-true
  non-Unix stub — the desktop app now correctly detects a listening
  daemon on Windows.
- **Platform-correct settings paths.** `settings.json` lives in
  `%APPDATA%\scholara` on Windows and `~/Library/Application Support/scholara`
  on macOS (honouring `XDG_CONFIG_HOME` everywhere), instead of the
  Unix-only `~/.config` fallback.
- **PDFium next to the executable.** The PDF backend now tries the
  sibling `pdfium[.dll]`/`libpdfium.dylib` in the executable's own folder
  before the system search path, so the Windows/macOS bundles (and any
  portable folder) just work with no environment variable.
- **No console flash on Windows.** Release builds of the desktop app set
  `windows_subsystem = "windows"` and spawn the daemon with
  `CREATE_NO_WINDOW`; debug builds keep the console for logs.
- **Windows CI green on all three OSes.** The multi-tag filter test no
  longer assumes ULID ids preserve insertion order (#37) and the CLI runs
  PDF ingestion on a large-stack thread so a non-PDF `--pdf` input cannot
  overflow the Windows stack (#38).

### Docs
- Listed on [Built with Rust](https://builtwithrust.com/projects/scholara);
  the README platform table now shows Windows/macOS desktop packages and
  gains per-OS install instructions.

### Fixed
- **Desktop polish (issues #13, #14, #16, #17).** Moving a paper to
  the trash now asks first — from the inspector and from the
  duplicates dialog (which it returns to) — with wording that says it
  is restorable, matching the permanent-delete confirmation that
  already existed. The command palette searches the whole live
  library through the database (title, authors, tags; at most 50
  rows, debounced off the UI thread) instead of filtering only the
  page loaded in the centre pane, so papers beyond page one or
  outside the current filter are reachable; commands filter on the
  same query and keyboard navigation is unchanged. Capped tag lists
  no longer drop tags silently: list cards and inspector tag
  suggestions show a "+N more" chip whose tooltip names the hidden
  tags, and the inspector (past 12) and sidebar (past 24) expand in
  place. The window has a 1024x640 minimum size, so the fixed-width
  sidebar and inspector cannot crush the centre pane.

### Added
- **Headless GPUI window tests (#15) and a pure-Rust PDF text
  fallback (#18).** The desktop crate gains `#[gpui::test]`
  window-behaviour tests on gpui-pre 0.3.14's `test-support` harness
  (dev-dependency only; the release binary is unchanged): the real
  window opens on a seeded fake library and renders it, `ctrl-k`
  opens the command palette through the key context, typing in the
  palette searches the whole library, and the delete-confirmation
  dialog opens over the workspace — no display server required, run
  by the existing desktop CI test step. When the PDFium shared
  library is missing, Scholara no longer loses PDFs entirely: a
  pure-Rust fallback backend in `scholara-pdf` (only `flate2`,
  already in the workspace tree — no new crate) extracts page count
  and text (plain/`FlateDecode` content and object streams,
  page-tree inheritance, WinAnsi and `ToUnicode` subset fonts), so
  full-text indexing, dropped-PDF identification and the reader's
  text view keep working; the reader says rendering needs PDFium
  instead of refusing to open the file. The fallback cannot
  rasterize and has no outline — a pure-Rust renderer remains
  future work, scoped with the neural-embeddings, plugin, mobile,
  i18n and cite-while-you-write plans in `docs/FEATURE_GAP.md`.
  `SCHOLARA_PDF_BACKEND=pure|pdfium` forces one backend for support
  and testing.
- **MCP depth, S3/R2 sync transport, WebDAV in the desktop app, and a
  macOS Intel release asset.** MCP grows to 12 tools:
  `get_citation_graph` (plus a `citation_graph` alias) now returns real
  edges — related-item links and duplicate groups (matched on
  DOI/ISBN/title), breadth-first to depth 3, capped at 200 nodes —
  instead of a lone node; Scholara stores no extracted reference
  lists, so the graph honestly never claims bibliographic citations.
  `add_paper` accepts full rich metadata (creators with roles, date,
  URL, abstract, tags, collections, on top of the existing identifier
  and container fields), and `get_item` (plus a `get_paper` alias)
  returns related items, attachments and an annotations summary
  (count + most recent 10, clipped). Group sync gains an
  S3-compatible transport (issue #11: AWS S3, Cloudflare R2, MinIO)
  with hand-written SigV4 signing over the existing `sha2` dependency
  (no AWS SDK), path-style PUT/GET/HEAD/LIST, the same `ops/` +
  `blobs/` layout with dedupe and hash verification, and
  `scholara sync --transport s3 --remote <endpoint>`; bucket, prefix
  and region come from `SCHOLARA_S3_*` and the keys from the
  environment only (`SCHOLARA_S3_*`/`AWS_*`), never stored or logged.
  It is mock-server tested; live buckets are untested, and there is
  no desktop form for S3 yet. The desktop Sync dialog gains WebDAV
  (issue #12): collection URL and username fields (remembered on the
  device), a masked password field that is session-only — settings
  are plain JSON and there is no OS-keyring integration yet, so the
  password is never written to disk — and a Test connection button
  (daemon `library.sync.test`, which also probes S3). The release
  workflow adds a `macos-x86_64` asset (issue #20), cross-compiled on
  the Apple Silicon runner; it takes effect from the next tag.
- **CSL-JSON and CSV import; Zotero import keeps the tree, notes and
  annotations.** `scholara import file.json` / `file.csv` (auto-detected,
  or `--format csl-json|csv`) round-trips Scholara's own CSL-JSON/CSV
  exports and reads common variants (CSL type/author/editor/issued
  date-parts/container/volume/issue/page/publisher/ISBN/ISSN/DOI/URL/
  abstract/keyword; CSV header aliases, quoted fields, `;`/`|`/`and`
  creators, tag splitting). Malformed CSV rows and title-less CSL
  records are reported and skipped, never fatal; duplicates — within
  the file or already in the library, by DOI, then ISBN, then
  normalised title — are skipped for every import format, so
  re-importing a file is a no-op. CSV collection ids this library
  does not know are dropped and counted. The Zotero importer now
  preserves the collection tree (`parentCollectionID` → `parent_id`,
  parents first; a missing/cyclic parent degrades to top-level with a
  report line), imports child notes (HTML to text, paragraph breaks
  kept; standalone notes are reported as skipped) and PDF annotations
  (text, comment, colour, 0-based page and rects from the position
  JSON, resolved through their attachment to the paper), and creates
  real attachment rows — filename/hash/size/mime in the op log, so
  imported files sync — instead of bare blob links. Attachment files
  are looked up under the attachment's own storage key first, then
  the parent item's. The import report counts notes, annotations and
  attachment rows brought across.
- **PDF reader depth (issues #8, #9, #22).** Highlights are real
  end to end: click/drag extracted lines (Shift-click extends) to
  select a passage, pick one of five colours, and Highlight saves
  one annotation with a rect per line — drawn back onto the page,
  listed with its colour and comment, editable (comment + recolour)
  and deletable in the reader, all through the synced annotation
  IPC. The reader gains a page-jump input (type a page, Enter),
  find-in-PDF across every page's extracted glyphs (match count,
  prev/next stepping, orange overlays on the page), a selectable
  page-text panel with Copy page text, and an outline/bookmarks
  panel from the PDF's own bookmark tree (`PdfBackend::outline`,
  PDFium `first_child`/`next_sibling` walk). Clicking a full-text
  passage hit now opens that paper's PDF at the matched page
  instead of only selecting the paper. The smoke test seeds a
  two-page outlined PDF and captures the reader view
  (`11-reader.png`). Still line-granular selection (no per-glyph
  drag on the raster, no underline/area/ink tools).
- **Clean-room embedded-metadata capture (issue #32).** The browser
  extension now harvests the page's embedded metadata from public
  standards only — HighWire `citation_*` tags (title, authors, date,
  journal/conference, volume, issue, pages, publisher, ISBN, ISSN,
  DOI/arXiv/PMID, `citation_pdf_url`, abstract, keywords), Dublin
  Core `DC.*`, schema.org JSON-LD (`ScholarlyArticle` and friends),
  OpenGraph, and COinS — and the connector maps it onto the item's
  rich fields (`scholara_ingest::embedded`, priority
  citation > JSON-LD > Dublin Core > COinS > OpenGraph). Three
  hand-written URL rules (arXiv abs/pdf, PubMed article, doi.org)
  cover identifier-only pages. DOI/arXiv/ISBN/PMID enrichment still
  fills only fields the page left missing, and an offline resolver
  still saves the capture exactly as submitted. Saving a paper the
  library already owns files onto the existing record instead of
  duplicating it. When the page advertises a PDF, it is downloaded
  through the validated attach path (`%PDF-` magic + 50 MiB cap) and
  attached; a PDF failure is reported in `pdf_status` and never
  loses the save. The popup gains a collection picker and a tag
  picker (existing tags plus new ones), backed by new authenticated
  `GET /v1/collections` and `GET /v1/tags` endpoints; IPC gains
  `library.collections.list`, `library.tags.list`,
  `library.duplicates.check` and `library.attachments.list`. This is
  generic embedded-metadata capture, not a site-translator corpus:
  pages that embed no standard metadata still save as title + URL.
- Annotations and attachment files now sync (issue #33, the rest).
  Highlights create/edit/delete as their own op-log entity
  (`annotations`, tombstoned deletes, whole-annotation HLC
  last-writer-wins; page/bbox/text/comment/colour travel, the local
  chunk rowid never does), and attachment rows sync the same way
  (`attachments`: link, rename and unlink, carrying filename, blob
  hash, size and MIME). The file bytes travel beside the op log in a
  content-addressed `blobs/` area on the folder, Git and WebDAV
  transports — deduplicated by BLAKE3 hash, verified against the
  hash on send and receipt (a corrupt blob is rejected and never
  stored), capped at 100 MiB per file. A peer that has the row but
  not yet the bytes shows the attachment as not-downloaded (in the
  inspector and the CLI sync report's `blobs_*` counts); downloaded
  PDFs are queued for full-text indexing. The single-file exchange
  carries rows only — embedding bytes would break older peers'
  import — and says so in its report. Existing libraries backfill
  annotations and attachments once on first upgraded open;
  duplicate merge re-emits moved highlights/attachments and
  tombstones dropped duplicates. IPC gains
  `library.attachment.delete` and `library.annotation.delete`.
  Still local by design: the last-read PDF page, feed settings and
  the retraction cache. Older peers skip the new op entities and
  ignore `blobs/`, so mixed groups keep syncing everything else.
- Favourites, reading state and notes now sync through the group op
  log (issue #33, in part). Starring/unstarring, reading
  status/priority changes and note create/edit/delete each append an
  op (`item_favorites`, `item_reading`, `notes`) in the same
  transaction as the row change, and replay last-writer-wins by HLC
  against that state's own row HLC — so a star toggle never blocks a
  concurrent metadata edit, and an item snapshot never clobbers
  them. Conflicts resolve whole-value: the newer favourite, the
  newer status+priority pair, or the newer whole note wins (no text
  merge); a note delete is a tombstone that beats older upserts,
  while a newer edit resurrects. Notes on a trashed paper are
  preserved and revive on restore; a note arriving before its paper
  is skipped safely and applies when re-pushed after it. Existing
  libraries backfill once on first upgraded open: starred papers,
  non-default reading state and every note emit ops so they
  propagate on the next sync (default state emits nothing, so a
  peer's untouched default cannot erase a real star). Duplicate
  merge re-emits moved notes and a gained star. IPC gains
  `library.note.delete`. Older peers skip the new op entities, so mixed
  groups keep syncing everything else.
- Multi-tag filter and subcollections. The sidebar tag list is now a
  multi-select: click several tags to keep only papers carrying all of
  them, switch the `All`/`Any` toggle next to `TAGS` for papers
  carrying at least one, and clear the selection in one click (the
  same all/any semantics as saved-search conditions). The CLI matches:
  `scholara list --tag ml --tag vision [--tag-mode any]`, and
  `list --collection <id>` includes subcollections. Collections form a
  real tree in the sidebar — indented rows, expand/collapse chevrons,
  a `+` on each row to create a subcollection under it, and rollup
  counts (papers in the collection or any descendant, matching the
  recursive list; toggle to own-only counts). Creating a collection
  under a missing parent, under itself, or in a cycle is refused.
  Deleting a collection keeps its papers and moves its
  subcollections up to its parent instead of deleting the branch; the
  tree and the reparenting sync through the group op log. CLI parity:
  `scholara collection create "NAME" [--parent ID]` (the flat
  `collection "NAME"` form still works), `collection list` (tree order
  with depths), `collection rename <id> "NAME" [--parent ID|--top-level]`
  and `collection delete <id>`. Libraries from before `parent_id`
  existed upgrade in place.
- Dropped-PDF identification: `scholara add --pdf <file.pdf>` and
  the desktop `+ Add` dialog's "Add a PDF" mode read the
  PDF's first pages in the daemon, extract a DOI (including
  doi.org links and line-broken DOIs), arXiv ID or ISBN, resolve
  the metadata through the existing CrossRef/OpenAlex, arXiv and
  Open Library/Google Books resolvers, check for a duplicate by
  DOI/ISBN/arXiv/title, and attach + index the file. A duplicate
  attaches to the existing record (re-adding the exact same file
  is a no-op). When identification or resolution fails — no
  identifier, offline, a scanned PDF with no text layer — a stub
  is saved instead, titled from the first page when a title could
  be read and otherwise from the filename, with the PDF attached
  and a clear status message: the file is never lost. IPC gains
  `library.add_pdf`.
- Citation styles: hand-written APA 7, MLA 9, Chicago author-date,
  IEEE and Vancouver formatters in `scholara-bib` (in-text citations
  and bibliographies, plain text and HTML with italic containers and
  linked DOIs; no vendored CSL corpus). The inspector gains a style
  picker with Copy citation / Copy bibliography buttons, the CLI
  gains `scholara cite --style apa [--html] [--bibliography] <ids...>`
  and `scholara bibliography --style ieee [--html] [ids...]`, and MCP
  gains a `format_citation` tool (10 tools). There is still no
  Word/LibreOffice/Google Docs cite-while-you-write plugin — copying
  from the app, CLI or MCP is the route.

## [0.1.0-alpha.5] — 2026-12-30

### Added
- Saved searches (smart collections): named field/operator/value
  conditions with match-all or match-any, live results and counts in
  the desktop sidebar, create/edit/delete in the app, and
  `scholara saved-search list|create|delete|items` on the CLI.
  Definitions sync through the group op log.
- PDF full-text indexing and passage search: attaching, downloading or
  importing a PDF indexes it in the background (per-page chunks with
  bounding boxes, BM25 + hashed-embedding hybrid ranking);
  `scholara index` backfills older attachments, `scholara attach`
  attaches from the CLI, `scholara search --full-text` and the desktop
  search box return grounded passages with page numbers, and MCP
  `search_full_text` / `get_paper_chunks` serve the same chunks.
- Tag colours and management: assign a colour per tag (coloured dots
  and chips in sidebar, list and inspector), rename/merge/delete tags
  from the sidebar or `scholara tag rename|color|delete|list`, and
  add/remove tags on a paper in the inspector or `scholara tag
  add|remove`. Tag changes sync through the group op log, and
  saved-search tag conditions follow renames.
- Bulk empty trash with confirmation and an exact trash count in the
  sidebar, trash view, `scholara trash --count` and
  `scholara empty-trash --yes`; one purge op per paper keeps group
  sync convergent.
- Inspector metadata editing: Edit button opens a full bibliographic
  form (type, title, creators, date/year, DOI/URL, journal, volume,
  issue, pages, publisher, ISBN/ISSN, edition, arXiv, PMID, abstract)
  with identifier normalisation/validation in the daemon; tags,
  collections, favourite, notes and attachments are never clobbered.
  CLI parity via `scholara edit`.
- Reading queue: unread/reading/read status plus priority 0-3 in the
  inspector, a priority-ordered Reading Queue sidebar view with live
  count, status/priority badges on paper cards, `scholara status` and
  `scholara queue`, and the PDF reader now reopens at the last-read
  page. Reading state is local-only, like favourites.
- Retraction alerts: check one paper or sweep DOI papers against
  CrossRef `updated-by` notices (retraction/withdrawal flag the paper;
  corrections and expressions of concern are recorded in the note),
  with a Retracted sidebar view, card/inspector warnings, an inspector
  check button, and `scholara retractions <id>|--all`. Offline checks
  preserve the previous state; results are a local cache, not synced.
- Related items: bidirectional manual links between papers in the
  inspector (link from the current list, click through, unlink), CLI
  `scholara related <id> [--link <id>|--unlink <id>]`, synced through
  the group op log with tombstones; trash hides links, restore revives
  them, duplicate merge rewires them.
- RSS/Atom feeds: subscribe in the sidebar or `scholara feed
  list|add|delete|refresh`; manual refresh files new entries as unread
  papers in a collection named after the feed, dedupes by entry key
  and by DOI/arXiv/title, and records DOI/arXiv ids found in entries.
  Feed settings are local-only; saved papers sync normally.

## [0.1.0-alpha.4] — 2026-12-30

### Added
- Add by identifier: paste a DOI, arXiv ID, ISBN or PMID into the
  desktop `+ Add` dialog (or `scholara add --identifier <id>`) and
  Scholara fetches the details from CrossRef/OpenAlex, arXiv, Open
  Library/Google Books or PubMed, refuses duplicates, and attaches
  the legal open-access PDF when one exists (arXiv/Unpaywall/OpenAlex;
  paywalls are never bypassed). `scholara add --doi <doi>` with no
  title does the same; `--no-pdf` skips the download.
- Duplicate merge: the Duplicates dialog can merge a group into its
  first record (missing fields filled, tags/collections unioned,
  notes/annotations/attachments moved, the duplicate trashed), also
  `scholara merge <keep> <drop>`.
- Rich bibliographic fields — journal/container, volume, issue, pages,
  publisher, ISBN, ISSN, edition, arXiv ID, PMID — stored in the
  library (existing libraries upgrade in place), shown in the
  inspector, and carried by BibLaTeX/BibTeX/RIS/CSL-JSON/CSV export,
  BibTeX/RIS import, and Zotero import.

## [0.1.0-alpha.3] — 2026-12-30

### Added
- Trash with restore and permanent delete. Deleting a paper now moves
  it to the trash and keeps its tags, authors, and collection
  memberships, so it can be brought back exactly as it was; permanent
  delete removes it for good. There is no bulk "empty trash" yet.
- More ways to move your library in and out: export to BibTeX, RIS,
  CSL-JSON, and CSV alongside BibLaTeX, and import BibTeX and RIS files
  from the command line (`scholara export --format …`,
  `scholara import file.bib`). These formats carry the fields Scholara
  stores today; journal, volume, and page details are not stored yet,
  so they cannot be exported or kept on import.
- Smarter browser capture: when a saved page carries a DOI or arXiv
  identifier, the connector looks it up on CrossRef or arXiv and fills
  in the missing title, authors, year, and abstract. Offline or when
  the lookup fails, the page is still saved as before.
- Issue and pull-request templates, and a feature-gap map
  (`docs/FEATURE_GAP.md`) comparing Scholara with Zotero honestly,
  including good first areas for contributors.

### Changed
- The MCP server now runs on `rmcp` 2.1 and speaks MCP protocol
  `2025-11-25`. It is still stdio only.

### Fixed
- The Settings panel opens where it should, and the desktop smoke test
  now checks the right coordinates.
- The Star Requirement check for pull requests: the fallback path that
  could leave a starred contributor blocked now works, covered by
  tests. See `CONTRIBUTING.md` for how the gate behaves.

## [0.1.0-alpha.2] — 2026-12-26

### Added
- `scholara-ui`: the GPUI desktop edition (Spec 04) — a native three-pane
  window (library sidebar, paper list, inspector), the command palette
  (`Cmd+K` / `Ctrl+K`) and the native PDF reader (PDFium tiles, a 32 MB LRU
  tile cache, zoom, page jump, highlight).
- The real Scholara brand mark, drawn from
  `assets/scholara-logo-transparent.png` and recoloured for the active theme.
- Themes: Midnight, Parchment and Ink, picked in Settings and remembered per
  device in `$XDG_CONFIG_HOME/scholara/settings.json` — never in the library
  file, which the daemon owns and which syncs.
- Collections: create, rename and delete from the sidebar. The papers stay.
- Duplicate detection: records grouped by DOI, then by normalised title.
- Zotero import (Spec 01): the app names the two Zotero paths and the daemon
  brings the papers, their creators, their tags and their PDF attachments
  across, with the blobs deduplicated on the way in.
- `desktop` workflow: the app is built, linted and smoke-tested under Xvfb on
  every push, and packaged as a Linux AppImage. A tagged build attaches the
  image to the release.
- The MCP tool `compare_papers`: two papers compared by DOI, title, year,
  creators and tags, with a verdict on whether they are the same paper.
- `scholara search --semantic`: the library ranked by the cosine similarity
  of its embeddings. The embedding is deterministic and local — no model
  download, no network — so the ranking is the same on every machine.
- `scholara-ai`: `cosine_similarity` over the 384-dim int8 vectors.
- Group libraries. The operation log can travel to a shared folder (a cloud
  drive, a sync folder, a network mount) or to a Git repository — a GitHub
  one, if you like — where it lives as ordinary files under `ops/`, so the
  group gets the history and the review for free. The **Sync** dialog picks
  the transport; `scholara sync <path> --transport folder|git` does the same
  from the command line.
- Group libraries over WebDAV: the operation log can also travel to a
  WebDAV collection (Nextcloud, Apache `mod_dav`, a hosted DAV folder) —
  the same `ops/` batch files, moved by MKCOL/PUT/PROPFIND with basic
  auth from `SCHOLARA_WEBDAV_USERNAME`/`SCHOLARA_WEBDAV_PASSWORD`.
  `scholara sync <collection-url> --transport webdav` from the CLI; the
  daemon refuses non-https remotes (loopback excepted) and never fetches
  a batch from another origin than the group's own server.
- Browser connector extension (Spec 05): a Manifest V3 one-click save
  popup (`crates/scholara-connector/extension`) that posts the active
  page to the local connector's `/v1/save` — arXiv pages as preprints
  with their year, doi.org links as journal articles.
- MCP `get_paper_chunks` and `create_annotation` are live: all eight MCP
  tools now work, over the same backend contract as the connector.
- Lucide icons in the desktop app: the sidebar scopes, settings gear,
  collection actions, star toggle and PDF toolbar now draw the Lucide
  set (ISC, embedded as SVG bytes) instead of Unicode glyphs that
  rendered in whatever font happened to cover them.
- `scholara group init` and `scholara group status`: set a group up (the
  local copy, the remote, and a README that tells the next member how to
  join) and ask what the group holds.
- The app remembers the group it belongs to, and the sidebar shows it with a
  one-click sync.

### Changed
- The Zotero importer runs in the daemon, which is the only writer of
  `library.sqlite`, and takes one of the two heavy-work permits while it
  runs.
- The inspector's citation comes from the real BibLaTeX exporter now
  (`scholara-bib`): correct entry type per item kind (a book is `@book`, a
  preprint is `@misc`, never `@article`), stable author+year cite keys,
  `and`-joined authors, and the DOI carried through. The button is
  labelled "Copy BibLaTeX" — copying is what it always did.
- `ImportReport` lives in `scholara-models`, so the app can render the
  outcome without depending on the importer and its HTTP stack.

### Fixed
- The daemon expands a leading `~` in the paths it is given, so the path the
  import dialog suggests can be typed as it stands.
- The layout no longer overlaps itself: the search field may shrink so the
  top-bar buttons stay on the bar, every dialog keeps its width but gives way
  on a narrow window and is capped so it cannot print over the frame around
  it, and long names (collections, tags, papers, PDF titles, status
  messages) are cut with an ellipsis instead of wrapping into the row below.
- The desktop crate's unit tests run in CI now. They never ran before, and
  one of them was wrong: it claimed the Midnight scheme was light and
  Parchment was dark, the opposite of the palettes.

### Planned
- `scholara-connector`: axum browser-extension bridge (Spec 05).
- Tier-2 `rquickjs` translators with 30s idle drop (Spec 05 AT2).
- `scholara-pdf` / `scholara-ai`: pdfium text+bbox, chunks, int8 vec search.
- Live MCP tools: `get_paper_chunks`, `create_annotation`.
- A neural encoder for the similarity search, so paraphrases are found too.
- Sync file transports: local folders, S3/R2/WebDAV.
- Streamable HTTP transport for `scholara-mcp` (after `rmcp` upgrade).

## [0.1.0-alpha.1] - 2026-12-04

First public alpha. Headless core works end-to-end; desktop UI and
PDF/RAG pipeline are not yet implemented.

### Added
- `scholara-models`: items, creators, collections, tags, keyset pages,
  filters, HLC op-log entries, domain events.
- `scholara-db`: single-writer SQLite (WAL, 8 MB cache, mmap, FTS5),
  keyset pagination, same-transaction HLC op-log, tombstones,
  BLAKE3 blob store, batch import path.
- `scholara-sync`: deterministic last-writer-wins replay, `pull_ops` /
  `push_ops` batch API, convergence tests.
- `scholara-core`: `AppEngine` mutation gateway, `DomainEvent`
  broadcasts, bounded heavy-task pool.
- `scholara-ipc`: length-prefixed JSON-RPC 2.0 Unix socket server + client.
- `scholara-cli`: `scholara` CLI and `scholara-d` daemon (mimalloc).
- `scholara-mcp`: 8 MCP tools over stdio (5 live, 3 explicit v0 stubs).
- `scholara-ingest`: `ZoteroImporter` seam, CrossRef / arXiv / OpenAlex
  resolvers with hermetic mock tests.
- `scholara-bib`: `Item` → BibLaTeX export.
- CI (fmt/clippy/test on Linux, Windows, macOS) and binary release
  workflow (x86_64 Linux, x86_64 Windows, ARM64 macOS).

### Known limitations
- Desktop UI, PDF text extraction, embeddings search, and browser
  connector are stub crates (compile, no behavior).
- `get_paper_chunks`, `create_annotation`, `compare_papers` MCP tools
  return explicit "unimplemented in v0" errors.
- Sync has no file/network transports yet (in-process API only).
- No Streamable HTTP transport for MCP (stdio only).
