# Scholara — AI Coding Agent Instructions (v2 — Desktop-First Lock)

You are building **Scholara**, an ultra-lightweight, local-first, open-source (Apache-2.0) Zotero alternative written in Rust.

## 1. Current Priority Lock (READ FIRST — ZERO DEVIATION)
The headless storage engine is already built. **Your ONLY job now is to fix the core bugs below and ship the native GPUI desktop app (`crates/scholara-ui`) + native PDF reader (`crates/scholara-pdf`).**

**HARD SCOPE BANS (DO NOT DO THESE):**
- **DO NOT** build, edit, or test any web app, HTML/JS UI, Tauri app, Electron app, or browser dashboard (`website/` is frozen — do not touch it).
- **DO NOT** add extra CLI flags, MCP stubs, or sync backends until `scholara-desktop` opens a real native GPUI window, renders the 3-pane library matching `docs/app-ui-mockup.png`, and opens/reads real PDFs.
- **DO NOT** waste tokens refactoring working crates that are not blocking the desktop app.
- **DO NOT** leave background shell processes running after a turn finishes.

## 2. Visual & UX Target (`crates/scholara-ui`)
Match the layout and dark-slate visual hierarchy in `docs/app-ui-mockup.png` (fixing the mockup's known flaws: show real version `env!("CARGO_PKG_VERSION")`, wrap/scroll long BibLaTeX lines so nothing clips, no typos):
1. **Top Bar:** Scholara logo + brand, global search input (`Cmd+K` / `Ctrl+K`), `+ Add` button (DOI/arXiv/PDF file picker), `Sync` button, Settings button.
2. **Left Sidebar:**
   - **Library:** `All Papers`, `Favorites`, `Unfiled` (each with live item counts from SQLite).
   - **Collections:** Tree list with live counts + create/rename/delete.
   - **Tags:** Tag pills with live counts + click-to-filter.
3. **Center Pane:**
   - **Library View:** Virtualized paper list/cards (title, authors, year, venue, colored tag pills, sort selector). Powered by SQLite keyset pagination — never load all items into a `Vec`.
   - **PDF Reader Tab:** Clicking an attachment opens a native GPU PDF tab in the center workspace (tiled `RenderImage` via `scholara-pdf`, 32 MB LRU cap, zoom, page jump, text selection, highlights).
4. **Right Inspector Pane:**
   - Selected paper title, authors, year, venue, DOI.
   - **Abstract** (scrollable).
   - **Citation** box with `Export BibLaTeX` + `Copy Citation` (APA/IEEE/Chicago via `hayagriva`).
   - **Notes** (editable Markdown persisted to SQLite `notes` table).
   - **Attachments** list (click to open PDF in center pane, `+ Attach PDF` button).

## 3. Non-Negotiable Architecture Rules
1. **Strict Crate Boundary:** ONLY `crates/scholara-ui` may depend on `gpui` or `gpui-component`. Every other crate must compile and pass tests headlessly with zero GPU/windowing dependencies.
2. **True Single-Writer Daemon:** ONLY `scholara-d` may call `AppEngine::open(&db)` (read-write).
   - `scholara-ui` opens `library.sqlite` via `LibraryDb::open_ro` for fast virtualized reads and sends ALL mutations over `scholara-ipc::Client` (auto-spawning `scholara-d` if no socket is listening).
   - `scholara-cli`, `scholara-mcp`, and `scholara-connector` MUST route mutations through `scholara-ipc::Client` when `scholara-d` is running (never open competing RW connections simultaneously).
3. **Clean-Room Apache-2.0:** Never copy code from Zotero or Rotero (both are AGPL-3.0).
4. **RAM Discipline (Hard Budgets):**
   - `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;` in **every** binary (`scholara`, `scholara-d`, `scholara-mcp`, `scholara-connector`, `scholara-ui`).
   - SQLite capped at 8 MB cache (`PRAGMA cache_size = -8000`) + WAL + mmap.
   - PDF tile cache capped at **32 MB LRU** (`scholara-pdf`); inactive PDF tabs hold **0 MB** of bitmaps.
   - Never run blocking SQLite calls directly on Tokio async worker threads inside `scholara-ipc` / `scholara-connector` — use `tokio::task::spawn_blocking`.
5. **GPUI Anti-Hallucination Rule:**
   - Before writing GPUI code, inspect the exact pinned `gpui` and `gpui-component` APIs in `~/.cargo/registry` or `~/.cargo/git` and update `docs/GPUI_COOKBOOK.md`.
   - Use modern GPUI types (`Entity<T>`, `Window`, `Context<Self>`, `cx.notify()`, `cx.spawn`), NOT obsolete Zed types (`View<T>`, `Model<T>`, `WindowContext`).
   - Build in small, compiling vertical slices: run `cargo check -p scholara-ui` after every single new component/file.

## 4. Required Agent Workflow (Follow Strictly)

### Where We Are (read before planning)
- The 12-item correctness fix pass from the spec-conformance review is **applied**
  (single-writer routing, delete cascade, atomic chunk+vector writes, chunker
  byte-offset rename + CRLF handling, true-LRU tile cache, independent sign hash,
  deterministic RRF, explicit `distance_metric=cosine`, FTS lone-quote fallback,
  HLC corrupt-entry guard, `is_favorite`/`notes`/`annotations` schema + sidebar
  counts, CORS order + mimalloc + `spawn_blocking`, `PdfBackend` seam +
  `hybrid_search` + shared `deep_link`).
- The native GPUI desktop app is **built and shipped** (`scholara-desktop`,
  a Linux AppImage on the `v0.1.0-alpha.1` release): the three-pane window,
  the command palette, the native PDF reader, themes, collections, duplicate
  detection, Zotero import and the group transports. Steps 2–4 below are done;
  the "next milestone" notes in this file are out of date.
- `crates/scholara-pdf` has the `PdfBackend` trait seam + `PdfTileCache`; the
  native pdfium path needs the PDFium shared library at run time, and a
  pure-Rust fallback is still future work.
- The group libraries are the op log over a transport
  (`scholara-sync::transport`): a peer file, a shared folder, or a Git
  repository. The transport moves the ops; the library merges them.

Work in **one small milestone at a time**, committing/verifying after each step:
- **Step 1 (Bug Fixes):** Fix single-writer IPC routing, Axum CORS layer order (`CorsLayer` must run *before* `check_bearer`), missing `mimalloc`, missing DB tables (`notes`, `annotations`, `is_favorite` + sidebar counts), and `hayagriva` CSL support in `scholara-bib`. Run `just verify-headless`.
- **Step 2 (GPUI Window Boot):** done — the three-pane window over a live
  SQLite library, with live IPC events.
- **Step 3 (Interactive Library & Details):** done — search, filters,
  `+ Add`, notes, citations, the command palette, the themes, the Zotero
  import and the group transports.
- **Step 4 (Native GPU PDF Reader):** done — `pdfium-render`, a 32 MB LRU
  tile cache, text/bbox extraction, and highlights saved as annotations.

The next milestones, in order: a neural encoder for the similarity search,
the browser connector, S3/R2/WebDAV transports on top of the folder and Git
ones, and `#[gpui::test]` coverage of the window.

## 5. Mandatory Verification Gate
Before reporting ANY step complete:
1. Run `cargo fmt --all -- --check`
2. Run `cargo clippy --workspace --all-targets -- -D warnings`
3. Run `cargo test --workspace`
4. Confirm zero orphaned background processes (`scholara-d`, `scholara-connector`) are left running.
5. Report only verified file paths, commands run, and actual build/test output — never claim a GUI works without compiling `scholara-desktop` cleanly.

CI splits this gate in two, because the desktop crate needs the PDFium
shared library and the headless crates do not:

- `ci` — fmt, clippy and tests for the headless workspace
  (`--exclude scholara-ui`) on Linux, Windows and macOS.
- `desktop` — clippy, release build, headless smoke test under Xvfb and
  the Linux AppImage for `crates/scholara-ui`, which the headless gate
  never builds.

## 6. Token Discipline & Tool Stack (MANDATORY)

A full workspace build plus a GPUI build is expensive, and the agent loop must
stay fast. The global stack defined in `~/AGENTS.md` is mandatory in this repo:

| Tool | Use it for | Never |
| --- | --- | --- |
| `graphify` | architecture + dependency questions — query the knowledge graph first | don't read dozens of files to answer "how does X connect to Y" |
| `rtk` | every shell command — output is condensed automatically | don't re-run a command because the output looked thin |
| `headroom` + `caveman` | context/memory compression; keep replies dense | don't echo whole files back or narrate reasoning step by step |
| `context7` | the current API of a crate (`pdfium-render`, `sqlite-vec`, `rmcp`, `axum`, `gpui`) | don't write crate code from memory — look it up |

Rules:
- **Point edits, not rewrites.** Use `Edit` for changes; reach for `Write` only
  for genuinely new files. Re-printing a whole file to change three lines burns
  the context window for nothing.
- **One verification gate per milestone**, not per file. While iterating,
  `cargo check -p <crate>` is enough; run `just verify-headless` once the
  milestone compiles.
- **Never paste command output into the reply.** Summarise it and quote only the
  lines that matter.
- **Read narrowly.** Use `Read` with `offset`/`limit` for the region you need,
  not the whole file.
- **After modifying sources, run `graphify update .`** to keep the knowledge
  graph current (AST-only, no API cost).

### Fresh-eyes review before committing an architectural change
For a new crate, a schema change, or an IPC method change, run a Goldfish
review with the EGM skills (`egm-review`, `egm-review-loop`) before committing
— spawn each reviewer as a **fresh subagent** so it starts with no conversation
history. That review is what produced the 12-item fix list above; it is far
cheaper than the bugs it catches.

### Single-writer discipline is not optional
Only `scholara-d` opens `library.sqlite` for writing. `scholara`, `scholara-mcp`
and `scholara-connector` proxy mutations over `scholara-ipc` by default and
accept `--standalone` only when they ARE the sole writer. Reads go through
`LibraryDb::open_ro`. Do not "just open the DB" to save a step.

