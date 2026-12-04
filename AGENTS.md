# Scholara — AI Coding Agent Instructions

You are building **Scholara**, an ultra-lightweight, local-first, open-source (Apache-2.0) Zotero alternative written in Rust with two editions:
1. `scholara-headless` (`scholara-d`, `scholara-cli`, `scholara-mcp`, `scholara-connector`) — zero GUI/GPU deps, target **12–25 MB RSS**.
2. `scholara-desktop` (`scholara-ui` on GPUI + `gpui-component`) — native GPU reader, target **45–80 MB RSS** with 5 PDFs open.

## Non-Negotiable Architecture Rules
1. **Strict Crate Boundary:** ONLY `crates/scholara-ui` may depend on `gpui` or `gpui-component`. Every other crate must compile and pass tests headlessly with zero windowing/GPU dependencies.
2. **Clean-Room Apache-2.0:** Never copy source code from Zotero or Rotero (both are AGPL-3.0). Implement all logic cleanly from our specs.
3. **RAM Discipline:**
   - Use `mimalloc` as the global allocator in `scholara-cli` and `scholara-ui`.
   - Never load the entire `items` table into a `Vec`. Always use SQLite keyset pagination.
   - Cap SQLite cache to 8 MB (`PRAGMA cache_size = -8000`) and enable `WAL` + `mmap`.
   - Cap PDF raster tile cache to 32 MB LRU. Background tabs must hold 0 MB of bitmaps.
   - Lazy-load `rquickjs` only when native metadata APIs fail; drop after 30s idle.
   - Store embeddings as `int8` in `sqlite-vec`, never raw float32 in RAM.
4. **GPUI Anti-Hallucination Rule:** GPUI is pre-1.0. Before writing or editing any code in `crates/scholara-ui`, read `docs/GPUI_COOKBOOK.md` and inspect the actual pinned crate source in `~/.cargo/registry` or `~/.cargo/git`. Never guess old Zed APIs (e.g., `View<T>` or `WindowContext` are obsolete; use `Entity<T>`, `Window`, and `Context<Self>`).
5. **Single-Writer SQLite:** Only `scholara-d` writes to `library.sqlite`. `scholara-ui` opens SQLite read-only for fast queries and sends all mutations over `scholara-ipc`.

## Mandatory Verification Gate
Before finishing ANY task or PR, run:
- For headless tasks: `just verify-headless`
- For UI or full-workspace tasks: `just verify-all`
Do not claim a task is complete until `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` all exit 0.

## Specs Directory
Always read the relevant spec before implementing a crate:
- `docs/ARCHITECTURE.md`
- `docs/GPUI_COOKBOOK.md`
- `docs/specs/01-database-and-sync.md`
- `docs/specs/02-pdf-and-rag.md`
- `docs/specs/03-ipc-and-mcp.md`
- `docs/specs/04-gpui-desktop.md`
- `docs/specs/05-ingest-and-connectors.md`
