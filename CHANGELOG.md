# Changelog

All notable changes to Scholara are documented here, following
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Planned
- `scholara-connector`: axum browser-extension bridge (Spec 05).
- Tier-2 `rquickjs` translators with 30s idle drop (Spec 05 AT2).
- `ZoteroImporter` EAV implementation + blob dedup report (Spec 01 AT1).
- `scholara-pdf` / `scholara-ai`: pdfium text+bbox, chunks, int8 vec search,
  32 MB TileCache (Spec 02).
- Live MCP tools: `get_paper_chunks`, `create_annotation`, `compare_papers`.
- Sync file transports: local folders, S3/R2/WebDAV.
- `scholara-ui`: GPUI desktop edition (Spec 04).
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
