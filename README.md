# Scholara

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/scholara-logo-transparent.png" />
    <img src="assets/logo.svg" alt="Scholara logo" width="128" />
  </picture>
</p>

<p align="center">
  <strong>Ultra-lightweight, local-first, open-source reference manager in Rust.</strong><br />
  A clean-room Apache-2.0 alternative to Zotero — a native GPU desktop app, a headless
  single-writer daemon, and an MCP server for AI clients.
</p>

<p align="center">
  <a href="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml"><img src="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/version-0.1.0--alpha.1-orange.svg" alt="0.1.0-alpha.1" />
  <img src="https://img.shields.io/badge/desktop-linux_(AppImage)-lightgrey.svg" alt="desktop platforms" />
  <a href="https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.1"><img src="https://img.shields.io/badge/download-AppImage-blue.svg" alt="Download" /></a>
</p>

> **Alpha status (v0.1.0-alpha.1).** The native desktop app is real: a GPUI
> window over a live SQLite library, with a native PDFium reader, a command
> palette, favorites, notes, attachments, three themes and a Zotero import. The
> headless core — database, sync, CLI, daemon, IPC, ingest and MCP server — is
> covered by **102 tests**, plus 10 more for the desktop crate's theme, logo
> and settings helpers. The browser connector and two MCP tools are still
> stubs. See [Limitations](#limitations--roadmap) before adopting.

---

## Features

| Area | Status | Notes |
|---|---|---|
| **Desktop app (GPUI)** | ✅ Working | Native 3-pane window: library sidebar, paper list, inspector (Linux AppImage today) |
| **Brand mark** | ✅ Working | The real Scholara mark, drawn by GPUI and re-coloured per theme |
| **Themes** | ✅ Working | Midnight / Parchment / Ink, picked in Settings and remembered on the device |
| **PDF reader** | ✅ Working | PDFium tiles, 32 MB LRU cache, zoom, page jump, highlight |
| **Command palette** | ✅ Working | `Cmd+K` / `Ctrl+K` — papers and commands, live filtering |
| **Library database** | ✅ Working | SQLite + WAL + FTS5, keyset pagination, 8 MB cache cap, mmap |
| **Tests** | ✅ Working | 105 headless tests on three operating systems, plus 12 for the desktop crate |
| **Search** | ✅ Working | Title, DOI, abstract, authors and tags in one query |
| **Collections** | ✅ Working | Create, rename and delete from the sidebar; the papers stay put |
| **Duplicate detection** | ✅ Working | Groups records by DOI, then by title, the way Zotero does |
| **Single-writer daemon** | ✅ Working | `scholara-d`, Unix-socket JSON-RPC; the app auto-spawns it |
| **HLC op-log + LWW sync** | ✅ Working | Deterministic convergence, tombstones, batch replay |
| **Group libraries** | ✅ Working | The op log over a peer file, a shared folder, a Git repository or a WebDAV server |
| **Favorites / Notes / Attachments** | ✅ Working | Persisted through the daemon, not the UI process |
| **CLI** | ✅ Working | `scholara` + `scholara-d`, with search and sync |
| **MCP server** | ⚠️ Partial | 6 of 8 tools live; the other two return an explicit error |
| **Metadata resolvers** | ✅ Working | CrossRef, arXiv, OpenAlex (mock-tested) |
| **BibLaTeX export** | ✅ Working | Stable cite keys |
| **Zotero import** | ✅ Working | From the desktop app's **Import** button: items, creators, tags and PDFs |
| **Similarity search** | ✅ Working | `scholara search --semantic`: local, deterministic embeddings, cosine ranking — no model download |
| **Browser connector** | 🚧 Stub | Spec 05 |

MCP tools: `search_library` ✅, `get_item` ✅, `add_paper` ✅,
`get_citation_graph` ✅ (in-process graph only), `export_bibliography` ✅,
`compare_papers` ✅ (compares two papers by DOI, title, year, creators and
tags, and says whether they are the same paper), `get_paper_chunks` 🚧,
`create_annotation` 🚧 — the last two answer with an explicit "not
implemented in v0" error instead of pretending to work.

**What is not usable yet**, in one place: no browser connector, no RSS
feeds, saved searches or plugins, and no sync transports beyond the file,
the shared folder, the Git repository and the WebDAV server (S3/R2 object
transports are still to come). A group shares one operation log
rather than a separate library per group. The similarity search is a
bootstrap: the embeddings are deterministic feature hashes, so exact words
match well but a paraphrase with no shared words is still missed — a neural
encoder is the next step.

---

## Screenshots

These are real screenshots of the running desktop app, not mockups. They are
captured by the `desktop` workflow on every push, so they cannot drift away
from the code.

**The desktop app** — three panes: library scope, collections, tags and the
group, the paper list, and the inspector for the selected paper.

![Scholara desktop app](docs/screenshots/scholara-desktop.png)

**The inspector** — the selected paper, its citation, an editable note that
persists to SQLite, and the attachment list.

![The inspector pane](docs/screenshots/scholara-inspector.png)

**Importing a Zotero library** — the two paths, and what the import brought
across.

![The Zotero import dialog](docs/screenshots/scholara-import.png)

**The settings** — the theme picker, with a swatch of every scheme.

![The settings dialog](docs/screenshots/scholara-settings.png)

**Parchment**, the light scheme, to show that the picker really repaints
the app.

![The Parchment theme](docs/screenshots/scholara-parchment.png)

**The command palette** — `Cmd+K` / `Ctrl+K`, or the button in the top bar,
searches the papers and the commands in one place.

![The command palette](docs/screenshots/scholara-palette.png)

---

## Architecture

```
┌─────────────┐   JSON-RPC/Unix    ┌──────────────────────────────┐
│ scholara CLI │─────────────────▶│          scholara-d          │
└─────────────┘                    │  AppEngine (single writer)   │
┌─────────────┐   MCP/stdio        │  LibraryDb (WAL + FTS5 +     │
│ AI clients  │─────────────────▶│   HLC op_log, LWW sync)      │
└─────────────┘                    └──────────────────────────────┘
        │ Browser connector (🚧)         │ GPUI desktop — reads read-only,
        └────────────────────────────────┘ sends every mutation over IPC
```

All mutations funnel through `AppEngine`: validate → SQLite write with a
same-transaction HLC op-log row → broadcast a `DomainEvent` to every
connected client. Heavy work (hashing, PDF parsing) runs on a bounded
2-task pool so resident memory stays flat.

**The UI never writes to `library.sqlite`.** It opens the file read-only
(`LibraryDb::open_ro`) for fast virtualized reads and sends every mutation
over `scholara-ipc::Client`. When no daemon is listening on the socket, the
desktop app starts one itself, so a fresh install works with no setup.

Crate layout (`crates/`): `models`, `db`, `sync`, `core`, `ipc`, `cli`,
`mcp`, `ingest`, `bib`, `pdf`, `ai` (🚧), `connector` (🚧), `ui`.
Full rules in [`AGENTS.md`](AGENTS.md), specs in [`docs/specs/`](docs/specs/).

---

## Installation

### Linux — AppImage (recommended)

Grab [`Scholara-0.1.0-alpha.1-x86_64.AppImage`](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.1)
from the [releases page](https://github.com/Zul-Qarnain/scholara/releases):

```bash
chmod +x Scholara-0.1.0-alpha.1-x86_64.AppImage
./Scholara-0.1.0-alpha.1-x86_64.AppImage
```

It runs on any modern x86-64 Linux — Arch, Ubuntu, Fedora, Debian, openSUSE —
with no system packages to install. PDFium is bundled inside the image.

To build the same image yourself:

```bash
sudo apt install squashfs-tools        # provides mksquashfs
# plus appimagetool from https://github.com/AppImage/AppImageKit/releases
SCHOLARA_PDFIUM_LIB=/path/to/pdfium/lib scripts/package-appimage.sh
```

The [`desktop` workflow](.github/workflows/desktop.yml) does exactly this on
every push to `main`: it builds the app, runs the window under Xvfb, uploads
screenshots and packages the AppImage as an artifact.

To install it into your menu:

```bash
sudo mv Scholara-0.1.0-alpha.1-x86_64.AppImage /opt/scholara.AppImage
sudo ln -s /opt/scholara.AppImage /usr/local/bin/scholara

# The desktop entry lives inside the image; copy it out to register it.
mkdir -p ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
cp /opt/scholara.AppDir/scholara.desktop ~/.local/share/applications/ 2>/dev/null || \
  (cd /tmp && ./Scholara-0.1.0-alpha.1-x86_64.AppImage --appimage-extract >/dev/null && \
   cp /tmp/squashfs-root/scholara.desktop ~/.local/share/applications/ && \
   cp /tmp/squashfs-root/scholara.png ~/.local/share/icons/hicolor/512x512/apps/scholara.png)
```

Your library lives in `~/.local/share/scholara/library.sqlite`, and the
daemon is copied to `~/.local/share/scholara/bin/scholara-d` on first run.

### From source (all platforms)

**Prerequisites:** Rust 1.85+ (`rustup`), C compiler, Git, and the
[PDFium](https://github.com/bblanchon/pdfium-binaries) shared library
(`libpdfium.so`) — the PDF reader links against it at run time.

```bash
git clone https://github.com/Zul-Qarnain/scholara.git
cd scholara

# The desktop app and the daemon it talks to
cargo build --release -p scholara-ui -p scholara-cli \
  --bin scholara-desktop --bin scholara-d

# Headless pieces
cargo build --release -p scholara-cli -p scholara-mcp
```

Binaries land in `target/release/`: `scholara-desktop`, `scholara-d`,
`scholara`, `scholara-mcp`.

Run it:

```bash
export LD_LIBRARY_PATH=/path/to/pdfium/lib:$LD_LIBRARY_PATH
./target/release/scholara-desktop --db ~/library.sqlite
```

**Building without a local machine:** every push runs the whole gate on
GitHub Actions — format, clippy and the test suite on ubuntu, windows and
macos, and a second workflow builds the desktop app, runs the real window
under Xvfb and packages the AppImage. Open the **Actions** tab to read the
result; nothing heavy has to run on your machine.

A Codespace still works for interactive work (open the repo → *Code →
Codespaces → Create codespace*), but it is not needed for the build.

> **No Python package.** Scholara is pure Rust by design (RAM discipline:
> 12–25 MB headless). There is no Python API to install. Distributable
> artifacts are native binaries.

---

## Usage

### Desktop app

| Action | How |
|---|---|
| Search | Type in the top bar — covers title, DOI, abstract, authors and tags |
| Command palette | `Cmd+K` (macOS) / `Ctrl+K` (Linux, Windows) |
| Filter | Click `All Papers`, `Favorites`, `Unfiled`, a collection, or a tag |
| Sort | `Newest` / `Oldest` / `Year ↓` / `A–Z` in the list header |
| Star a paper | ★ in the inspector |
| Edit a note | The NOTES box in the inspector → **Save note** |
| Open a PDF | Click an attachment → it opens in the centre workspace |
| Add a PDF | **+ Attach PDF** in the inspector |
| New collection | **+** next to `COLLECTIONS` in the sidebar |
| Rename / delete a collection | **✎** / **✕** on the collection row |
| Review duplicates | **Duplicates** in the sidebar → remove the copies you do not want |
| Import from Zotero | **Import** in the top bar → point at `zotero.sqlite` and the storage folder |
| Change the theme | The gear in the top bar → **Settings → Appearance**, or type `Parchment` in the palette |
| Sync | **Sync** in the top bar, or the `Sync` palette command |

### Themes

The shell ships three schemes, picked in **Settings → Appearance** and applied
at once:

| Scheme | What it is |
|---|---|
| **Midnight** | The blue-slate of `docs/app-ui-mockup.png` — the default |
| **Parchment** | Warm paper, the brand mark drawn in ink |
| **Ink** | Warm dark, the brand mark in cream with a gold accent |

The choice is a property of the device, so it is kept in
`$XDG_CONFIG_HOME/scholara/settings.json` — never in `library.sqlite`, which
the daemon owns and which syncs to other devices.

The library file defaults to `./library.sqlite`; override it with `--db <path>`
or `$SCHOLARA_DB`.

### CLI

| Command | What it does |
|---|---|
| `scholara add "TITLE" [--kind preprint\|journal_article\|book] [--year Y]` | Adds a paper |
| `scholara list [--query Q] [--limit N]` | Lists papers as JSON (keyset pages) |
| `scholara delete <id>` | Soft-deletes a paper (tombstone + op-log) |
| `scholara collection "NAME" [--parent ID]` | Creates or updates a collection |
| `scholara serve [--socket PATH]` | Runs the IPC daemon in the foreground |
| `scholara search "TEXT" [--semantic] [--limit N]` | Searches the library; `--semantic` ranks by embedding similarity |
| `scholara sync <PATH> [--transport file\|folder\|git] [--remote URL] [--branch B]` | Exchanges the op log with a peer or a group |
| `scholara group init <PATH> --remote <URL>` | Sets up a group: the local copy, the remote and a README for the next member |
| `scholara group status <PATH> --remote <URL>` | What the group holds, and what this library has of it |

```bash
$ scholara --db library.sqlite add "Deep Learning" --kind preprint --year 2016
{"deep_link":"scholara://item/01M90…","hlc":"1796395…","id":"01M90…"}

$ scholara --db library.sqlite list --query deep
{
  "items": [{ "id": "01M90…", "title": "Deep Learning", "year": 2016, "creators": "" }],
  "next_cursor": null
}
```

Every mutation goes to the running daemon over IPC. Pass `--standalone` when
no daemon is running and this process should be the single writer.

### Group libraries

Several people working on the same papers can share one library. Everyone
points their copy at the same place, and the operations are merged there:
last writer wins, so the same paper edited in two places keeps the newer
edit and the older one is skipped.

Three places to meet, chosen in the app's **Sync** dialog or on the command
line:

| Transport | The group is | Good for |
|---|---|---|
| `file` | one JSONL file | handing a library over by hand |
| `folder` | a shared folder — a cloud drive, a sync folder, a network mount | a small group on Dropbox, OneDrive or Syncthing |
| `git` | a Git repository | a group working on a repository together |

**The Git one is the interesting one.** The operation log lives in the
repository as ordinary files under `ops/`, so the group gets the history,
the blame and the pull request that a Git workflow already gives you — and
the repository can be a GitHub one:

```bash
# the first member sets the group up: the local copy, the remote, and a
# README that tells the next member how to join
$ scholara group init ~/papers-group --remote git@github.com:our-lab/papers.git
{"branch":"main","path":"~/papers-group","remote":"git@github.com:our-lab/papers.git","transport":"git"}

# every member points their library at it
$ scholara --db library.sqlite sync ~/papers-group \
    --transport git --remote git@github.com:our-lab/papers.git --branch main
{"applied":3,"exported":2,"skipped":1,"transport":"git"}

# and asks what the group holds
$ scholara group status ~/papers-group --remote git@github.com:our-lab/papers.git
{
  "branch": "main",
  "group_ops": 41,
  "local_ops": 39,
  "path": "~/papers-group",
  "remote": "git@github.com:our-lab/papers.git",
  "transport": "git"
}
```

The daemon is the single writer, so the exchange always happens there; the
app and the CLI only name the place. In the app the connection is remembered
on the device — the sidebar shows the group and syncs it with one click.

### Daemon (single writer) and IPC

```bash
$ scholara-d --db library.sqlite --socket /tmp/scholara-$USER.sock
scholara-d ready socket=/tmp/scholara-user.sock db=library.sqlite
```

The desktop app starts this daemon for you when it is not already running.

### MCP server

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

---

## Development

```bash
just verify-headless   # fmt --check + clippy -D warnings + tests
just verify-all        # the above + the GPUI desktop build
```

CI runs the headless gate on **ubuntu, windows and macos** for every push to
`main`, and a second workflow builds the GPUI desktop app on ubuntu: it
lints `scholara-ui`, builds it, runs the real window under Xvfb and uploads
screenshots, then packages the AppImage.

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

- PDFium is a run-time shared library, not vendored into the source tree
  (it *is* bundled in the AppImage).
- No `#[gpui::test]` coverage for `crates/scholara-ui`: the window is built,
  linted and smoke-tested under Xvfb by the `desktop` workflow, and the
  theme/logo/settings helpers have unit tests, but there is still no
  automated test of the window's behaviour.
- Duplicate detection groups by DOI and by normalised title; it does not yet
  compare author lists or publication years.
- The similarity search uses deterministic feature-hashed embeddings (384-dim
  int8). It needs no model and no network, but it matches words, not meaning:
  a paraphrase that shares no words with the query is not found.
- The `Year ↓` sort reads `COALESCE(year, 0)`, which is not indexed; it is
  the first thing that will slow down on a very large library.
- Attachments are not written to the op-log, so they do not travel through
  sync yet.
- MCP `get_paper_chunks` and `create_annotation` return explicit v0 errors.
- Sync moves over the file, folder, Git and WebDAV transports; S3/R2 object
  transports are still to come.
- MCP transport is stdio only (Streamable HTTP after the `rmcp` upgrade).
- `rmcp` is still on `0.1.5`, so Dependabot reports five advisories against
  it. All five are in the Streamable HTTP server transport and in the OAuth
  client, and neither is enabled here — the MCP server is stdio only
  (`features = ["server", "transport-io"]`). The upgrade to the current
  `rmcp` is a real API migration (the `tool_router` macros replaced the
  hand-written handler), and it is on the roadmap rather than done here.
- No RSS feeds, saved searches or plugin support yet — the
  parts of Zotero that are not a local-first library.

Roadmap order: embeddings pipeline → browser connector → S3/R2 transports →
plugin support. GitHub Releases publishing is done: a tagged build attaches
the AppImage to the release automatically. Tracked in
[`CHANGELOG.md`](CHANGELOG.md) and the specs.

---

## License

Apache-2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
Clean-room implementation: no Zotero/Rotero (AGPL) code was used or referenced.
