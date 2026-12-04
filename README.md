# Scholara

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/scholara-logo-transparent.png" />
    <img src="assets/logo.svg" alt="Scholara logo" width="128" />
  </picture>
</p>

<p align="center">
  <strong>Ultra-lightweight, local-first, open-source reference manager in Rust.</strong><br />
  A clean-room Apache-2.0 alternative to Zotero — headless daemon today, native GPU desktop tomorrow.
</p>

<p align="center">
  <a href="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml"><img src="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/version-0.1.0--alpha.1-orange.svg" alt="0.1.0-alpha.1" />
  <img src="https://img.shields.io/badge/platforms-linux_%7C_windows_%7C_macos-lightgrey.svg" alt="platforms" />
</p>

> **Alpha status (v0.1.0-alpha.1).** The headless core — library database,
> sync, CLI, daemon, IPC, and MCP server — works end-to-end and is covered
> by 25+ tests. The desktop UI, PDF/RAG pipeline, browser connector, and
> three MCP tools are still stubs that return explicit "unimplemented in v0"
> errors. See [Limitations](#limitations--roadmap) before adopting.

---

## Features

| Area | Status | Notes |
|---|---|---|
| Library database (SQLite, WAL, FTS5) | ✅ Working | Keyset pagination, 8 MB cache cap, mmap reads |
| HLC op-log + LWW sync | ✅ Working | Deterministic convergence, tombstones, batch replay |
| CLI (`scholara`) | ✅ Working | add / list / delete / collections / serve |
| Daemon (`scholara-d`) | ✅ Working | Single writer, Unix-socket JSON-RPC |
| MCP server (`scholara-mcp`) | ⚠️ Partial | 5 of 8 tools live; see below |
| Metadata resolvers | ✅ Working | CrossRef, arXiv, OpenAlex (mock-tested) |
| BibLaTeX export | ✅ Working | Stable cite keys |
| Browser connector | 🚧 Stub | Spec 05; coming next |
| PDF engine + RAG | 🚧 Stub | Spec 02; needs `pdfium` + `sqlite-vec` |
| Desktop UI (GPUI) | 🚧 Stub | Spec 04; needs cookbook-driven implementation |

MCP tools: `search_library` ✅, `get_item` ✅, `add_paper` ✅,
`get_citation_graph` ✅ (node-only), `export_bibliography` ✅,
`get_paper_chunks` 🚧, `create_annotation` 🚧, `compare_papers` 🚧.

---

## Architecture

```
┌─────────────┐   JSON-RPC/Unix    ┌──────────────────────────────┐
│ scholara CLI │─────────────────▶│          scholara-d          │
└─────────────┘                    │  AppEngine (single writer)   │
┌─────────────┐   MCP/stdio        │  LibraryDb (WAL + FTS5 +     │
│ AI clients  │─────────────────▶│   HLC op_log, LWW sync)      │
└─────────────┘                    └──────────────────────────────┘
        │ Browser connector (🚧)         │ GPUI desktop, read-only (🚧)
        └────────────────────────────────┘
```

All mutations funnel through `AppEngine`: validate → SQLite write with a
same-transaction HLC op-log row → broadcast a `DomainEvent` to every
connected client. Heavy work (hashing, PDF parsing) runs on a bounded
2-task pool so resident memory stays flat. The UI opens the database
read-only; only the daemon writes.

Crate layout (`crates/`): `models`, `db`, `sync`, `core`, `ipc`, `cli`,
`mcp`, `ingest`, `bib`, `pdf` (🚧), `ai` (🚧), `connector` (🚧), `ui` (🚧).
Full rules in [`AGENTS.md`](AGENTS.md), specs in [`docs/specs/`](docs/specs/).

---

## Installation

**Prerequisites:** Rust 1.85+ (`rustup`), C compiler, Git.

**From source (all platforms):**
```bash
git clone https://github.com/Zul-Qarnain/scholara.git
cd scholara
cargo build --release -p scholara-cli -p scholara-mcp
# Binaries: target/release/scholara, target/release/scholara-d,
#           target/release/scholara-mcp
```

**Prebuilt binaries:** see [Releases](https://github.com/Zul-Qarnain/scholara/releases)
— `x86_64` Linux (tarball), `x86_64` Windows (zip), `arm64` macOS (tarball) —
published automatically for every `v*` tag.

**One-command dev environment (GitHub Codespaces, 2-core friendly):**
open the repo → *Code → Codespaces → Create codespace*. Everything
compiles remotely; nothing heavy runs on your machine.

> **No Python package.** Scholara is pure Rust by design (RAM discipline:
> 12–25 MB headless). There is no Python API to install. distributable
> artifacts are native binaries.

---

## Usage

Initialize a library and add a paper:
```bash
$ scholara --db library.sqlite add "Deep Learning" --kind preprint --year 2016
{"deep_link":"scholara://item/01M90…","hlc":"1796395…","id":"01M90…"}

$ scholara --db library.sqlite list --query deep
{
  "items": [{ "id": "01M90…", "title": "Deep Learning", "year": 2016, "creators": "" }],
  "next_cursor": null
}
```

Run the daemon (single writer) and talk to it over IPC:
```bash
$ scholara-d --db library.sqlite --socket /tmp/scholara-$USER.sock
scholara-d ready socket=/tmp/scholara-user.sock db=library.sqlite
```

Resolve metadata without storing anything:
```bash
# (library API; used internally by add flows and the MCP server)
CrossRef / arXiv / OpenAlex → normalized Item JSON
```

Export reading lists:
```bash
$ scholara-mcp --db library.sqlite   # MCP server over stdio
```
Claude Code / Claude Desktop (`~/.claude.json` or `claude_desktop_config.json`):
```json
{ "mcpServers": { "scholara": {
    "command": "/path/to/scholara-mcp",
    "args": ["--db", "/path/to/library.sqlite"] } } }
```
Then ask: *"search my library for quantum papers and export them as BibLaTeX"*.

Verify a checkout (mandatory before any PR):
```bash
just verify-headless   # fmt --check + clippy -D warnings + tests
```

---

## Screenshots

No GUI exists yet, so there are no real screenshots. Below is the **UI
concept** for the future GPUI desktop (Spec 04) — a design target, not a
screenshot. It correctly shows the planned 3-pane layout (Library sidebar /
paper list / Details with abstract, citation, Export BibLaTeX, notes,
attachments), but it carries mockup flaws: a wrong version number, a typo
in the citation ("Adapttion"), and a clipped citation block. Do not treat
it as the current app.

![Scholara desktop UI concept (Spec 04 target)](docs/app-ui-mockup.png)

The working alpha is the CLI — see the session transcript under
[Usage](#usage). The `assets/logo.svg` placeholder (light-mode fallback
in the header) is replaced by the official artwork.

---

## Contributing

1. Read [`AGENTS.md`](AGENTS.md) — crate boundaries, RAM discipline,
   and the verification gate are non-negotiable.
2. Read the relevant spec in [`docs/specs/`](docs/specs/) *before* touching a crate.
3. Small, tested PRs: `just verify-headless` must pass on Linux, Windows, and macOS (CI enforces this).
4. Rust edition 2024, `cargo fmt`, `clippy -D warnings`, tests for new behavior.

---

## Limitations & roadmap

This is an **alpha**, not production software:
- No desktop UI, no PDF ingestion, no embeddings search yet.
- MCP `get_paper_chunks`, `create_annotation`, `compare_papers` return explicit v0 errors.
- Sync is an in-process API; folder/S3/R2 transports are pending.
- MCP transport is stdio only (Streamable HTTP after the `rmcp` upgrade).

Roadmap order: connector → Tier-2 translators + Zotero importer →
PDF/AI pipeline → GPUI desktop. Tracked in [`CHANGELOG.md`](CHANGELOG.md)
and the specs.

---

## License

Apache-2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
Clean-room implementation: no Zotero/Rotero (AGPL) code was used or referenced.
