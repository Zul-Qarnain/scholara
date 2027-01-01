# Scholara

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/scholara-logo-transparent.png" />
    <img src="assets/logo.svg" alt="Scholara logo" width="128" />
  </picture>
</p>

<p align="center">
  <strong>A local-first, open-source reference manager written in Rust.</strong><br />
  Native desktop app, PDF reader, BibLaTeX export, group sync and an MCP server.
</p>

<p align="center">
  <a href="https://github.com/Zul-Qarnain/scholara/releases"><b>Download</b></a> ·
  <a href="#installation">Install</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#contributing">Contributing</a>
</p>

<p align="center">
  <a href="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml"><img src="https://github.com/Zul-Qarnain/scholara/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/version-0.1.0--alpha.11-orange.svg" alt="0.1.0-alpha.11" />
  <a href="https://builtwithrust.com/projects/scholara"><img src="https://img.shields.io/badge/listed%20on-Built%20with%20Rust-orange.svg" alt="Listed on Built with Rust" /></a>
</p>

![Scholara desktop app](docs/screenshots/scholara-desktop.png)

> **Alpha software.** Back up your library before importing into it. See [Limitations](#limitations--roadmap).

## Features

- **Library:** collections with subcollections (tree sidebar, rollup counts, recursive view), multi-tag filtering (match all/any), saved searches (smart collections with live results), coloured tags with rename/merge/delete, favorites, notes, attachments, duplicate detection and merge, related-item links, and a trash with restore and permanent delete
- **Search:** title, authors, DOI, abstract and tags, plus full-text passage search inside indexed PDFs (page + snippet) in the app, `search --full-text`, and MCP; local similarity ranking with `search --semantic`
- **Safety:** CrossRef retraction/update checks with a Retracted view and warnings before citing
- **Reading:** priority reading queue (unread/reading/read + priority 0-3), built-in PDFium reader with zoom, page-jump input, find-in-PDF, outline/bookmarks, selectable/copyable page text, coloured highlights with comments (create/edit/delete, synced), passage clicks that open the PDF at the matched page, and remembered last-read page
- **Citing:** APA 7, MLA 9, Chicago author-date, IEEE and Vancouver citations and bibliographies (inspector style picker with copy buttons, `scholara cite` / `scholara bibliography`, MCP `format_citation`; plain text and HTML), plus BibLaTeX, BibTeX, RIS, CSL-JSON and CSV export with stable keys, carrying journal/volume/issue/pages/publisher/ISBN/ISSN/edition
- **Migration:** Zotero import (items, creators, tags, collection tree, child notes, PDF annotations, attachment files); BibTeX, RIS, CSL-JSON and CSV import from the CLI (duplicates skipped by DOI/ISBN/title)
- **Feeds:** RSS/Atom subscriptions refreshed manually into a collection as unread papers
- **Capture:** add by identifier — paste a DOI, arXiv ID, ISBN or PMID in the desktop `+ Add` dialog or `scholara add --identifier <id>` and the metadata (plus the legal open-access PDF, when one exists) is fetched automatically; add by PDF — `scholara add --pdf <file.pdf>` (or "Add a PDF" in `+ Add`) identifies a dropped PDF from its first pages, resolves and attaches it, and keeps a stub with the file attached when identification fails; browser extension save with clean-room embedded-metadata capture (`citation_*`, Dublin Core, JSON-LD, OpenGraph, COinS, plus arXiv/PubMed/doi.org URL rules), the page's advertised PDF attached when it has one, a collection/tag picker in the popup, duplicate saves filed onto the existing record, and CrossRef/arXiv enrichment filling only missing fields — with an offline fallback that still saves the page. Generic embedded metadata, not thousands of site translators: pages embedding no standard metadata save as title + URL
- **Group sync:** shared file, folder, Git repository, WebDAV or S3/R2 object storage — items, collections, saved searches, tags, related links, favorites, reading status/priority, notes, highlights and attachment rows travel through the op log (last writer wins), and the attachment files themselves travel as hash-verified blobs on the folder/Git/WebDAV/S3 transports (the single file carries rows only, shown not-downloaded)
- **Automation:** CLI, single-writer daemon, MCP server (12 tools) and a browser extension

What is missing compared with Zotero — the thousands of other CSL
styles, a Word/LibreOffice cite-while-you-write plugin, more — is
mapped honestly in
[`docs/FEATURE_GAP.md`](docs/FEATURE_GAP.md), including good first areas
for contributors.

| Platform | Desktop app | CLI, daemon, MCP |
|---|---|---|
| Linux x86-64 | AppImage | Yes |
| Linux ARM64 (Raspberry Pi, ARM servers/laptops) | — (headless only) | Yes |
| Windows x86-64 | Portable ZIP (bundled PDFium) | Yes |
| macOS (Apple Silicon) | `Scholara.app` ZIP (ad-hoc signed) | Yes |
| macOS (Intel x86-64) | `Scholara.app` ZIP (ad-hoc signed) | Yes |
| Android phone/tablet (Termux) | — | Yes (`aarch64-linux-android`) |
| Android APK | Mobile v3 UI, same as iOS (alpha) | — |
| iOS | Simulator build only, unsigned (alpha) | — |

Scholara is listed on [Built with Rust](https://builtwithrust.com/projects/scholara).

MCP tools: `search_library`, `search_full_text`, `get_item`, `get_paper` (alias), `add_paper` (full rich metadata), `get_citation_graph`, `citation_graph` (alias; related-item and duplicate-group edges — Scholara stores no extracted reference lists, so it never invents citations), `export_bibliography`, `compare_papers`, `get_paper_chunks`, `create_annotation`, `format_citation`. `get_item`/`get_paper` also return related items, attachments and an annotations summary.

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
        │ Browser connector              │ GPUI desktop — reads read-only,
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
`mcp`, `ingest`, `bib`, `pdf`, `ai`, `connector`, `ui`.
Full rules in [`AGENTS.md`](AGENTS.md), specs in [`docs/specs/`](docs/specs/).

---

## Installation

### Linux — AppImage (recommended)

Grab [`Scholara-0.1.0-alpha.11-x86_64.AppImage`](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.11)
from the [releases page](https://github.com/Zul-Qarnain/scholara/releases):

```bash
chmod +x Scholara-0.1.0-alpha.11-x86_64.AppImage
./Scholara-0.1.0-alpha.11-x86_64.AppImage
```

It runs on any modern x86-64 Linux — Arch, Ubuntu, Fedora, Debian, openSUSE —
with no system packages to install. PDFium is bundled inside the image.

To build the same image yourself:

```bash
sudo apt install squashfs-tools        # provides mksquashfs
# plus either appimagetool on your PATH, or APPIMAGE_RUNTIME pointing at a
# type-2 runtime file — the desktop workflow fetches one and passes it in
SCHOLARA_PDFIUM_LIB=/path/to/pdfium/lib scripts/package-appimage.sh
```

The [`desktop` workflow](.github/workflows/desktop.yml) does exactly this on
every push to `main`: it builds the app, runs the window under Xvfb, uploads
screenshots and packages the AppImage as an artifact.

To install it into your menu:

```bash
sudo mv Scholara-0.1.0-alpha.11-x86_64.AppImage /opt/scholara.AppImage
sudo ln -s /opt/scholara.AppImage /usr/local/bin/scholara

# The desktop entry lives inside the image; copy it out to register it.
mkdir -p ~/.local/share/applications ~/.local/share/icons/hicolor/512x512/apps
cp /opt/scholara.AppDir/scholara.desktop ~/.local/share/applications/ 2>/dev/null || \
  (cd /tmp && ./Scholara-0.1.0-alpha.11-x86_64.AppImage --appimage-extract >/dev/null && \
   cp /tmp/squashfs-root/scholara.desktop ~/.local/share/applications/ && \
   cp /tmp/squashfs-root/scholara.png ~/.local/share/icons/hicolor/512x512/apps/scholara.png)
```

Your library lives in `~/.local/share/scholara/library.sqlite`, and the
daemon is copied to `~/.local/share/scholara/bin/scholara-d` on first run.

### Windows — portable ZIP

Grab `Scholara-0.1.0-alpha.11-windows-x64.zip` from the
[releases page](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.11),
unzip it anywhere, and run `scholara-desktop.exe`. No installer and no
system packages: the daemon, the CLI (`scholara.exe`, `scholara-mcp.exe`)
and `pdfium.dll` are in the same folder. The ZIP is unsigned, so Windows
SmartScreen may warn on first run — choose *More info → Run anyway*.

To build the same ZIP yourself: `scripts/package-windows.ps1` (PowerShell,
needs `SCHOLARA_PDFIUM_LIB` pointing at the folder holding `pdfium.dll`).

### macOS — app bundle (Apple Silicon and Intel)

Grab `Scholara-0.1.0-alpha.11-macos-arm64.zip` (Apple Silicon) or
`Scholara-0.1.0-alpha.11-macos-x86_64.zip` (Intel) from the
[releases page](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.11),
unzip, and drag `Scholara.app` to `/Applications`. A `cli/` folder with
`scholara`, `scholara-d` and `scholara-mcp` sits next to the app. The
bundle is ad-hoc signed, not notarized: on first launch after downloading,
right-click the app → *Open*, or run `xattr -cr /Applications/Scholara.app`.

To build the same bundle yourself: `bash scripts/package-macos.sh <target>`
(`aarch64-apple-darwin` or `x86_64-apple-darwin`, needs
`SCHOLARA_PDFIUM_LIB` pointing at the folder holding `libpdfium.dylib`).

### Linux ARM64 — Raspberry Pi, ARM servers and laptops

Grab `scholara-v0.1.0-alpha.11-aarch64-unknown-linux-gnu.tar.gz` from the
[releases page](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.11)
(CLI, daemon and MCP — there is no ARM64 desktop build yet):

```bash
tar xzf scholara-v0.1.0-alpha.11-aarch64-unknown-linux-gnu.tar.gz
cd scholara-v0.1.0-alpha.11-aarch64-unknown-linux-gnu
./scholara --help
```

### Android — Termux (CLI + daemon on your phone)

The `aarch64-linux-android` build is a Bionic binary: it runs in
[Termux](https://termux.dev) on ARM64 Android devices (a glibc build
cannot exec on Android at all). The desktop GPUI app does not run on
Android — use the CLI in Termux, or the APK viewer below.

```bash
# In Termux (install it from termux.dev or F-Droid, not the Play Store):
mkdir -p ~/scholara-bin && cd ~/scholara-bin
curl -fLO https://github.com/Zul-Qarnain/scholara/releases/download/v0.1.0-alpha.11/scholara-v0.1.0-alpha.11-aarch64-linux-android.tar.gz
tar xzf scholara-v0.1.0-alpha.11-aarch64-linux-android.tar.gz
cp scholara-v0.1.0-alpha.11-aarch64-linux-android/scholara \
   scholara-v0.1.0-alpha.11-aarch64-linux-android/scholara-d \
   scholara-v0.1.0-alpha.11-aarch64-linux-android/scholara-mcp \
   "$PREFIX/bin/"
scholara --help
```

Install into `$PREFIX/bin` (Termux's own prefix), **not** `/sdcard` —
Android makes `execve` from shared storage impossible. Two Termux
notes: (1) there is no PDFium on Android builds, so PDF text extraction
uses the built-in pure-Rust fallback (text yes, page images no);
(2) Android 12+ may kill long-running background processes ("phantom
process" limits) — keep Termux in the foreground while `scholara-d`
runs, and exempt Termux from battery optimisation.

### Android app (APK) — Scholara on your phone

`Scholara-android-v0.1.0-alpha.11.apk` on the
[releases page](https://github.com/Zul-Qarnain/scholara/releases/tag/v0.1.0-alpha.11)
is a native app (Java shell; the Rust core is bundled over JNI for
future sync) with the **mobile v3 interface** — hamburger drawer,
bottom navigation, library cards, inspector, command palette and
themes (Midnight/Parchment/Ink plus custom themes). Android and iOS
show the identical UI; see [`docs/MOBILE_UI.md`](docs/MOBILE_UI.md).
The library **starts empty** and lives in the app's own writable
SQLite file: add manually, by identifier, or import BibTeX/RIS;
delete/trash/restore, single-file backup export/restore and custom
themes all work on-device. Example papers load only from the
labelled demo action in Settings. Identifier metadata fetching works on-device. Sync is not wired
yet and says so in the app.
Debug-signed (there is no release keystore in CI).

Install it:

1. Download the APK on the phone.
2. Allow installs from unknown sources for your browser/files app:
   *Settings → Apps → Special app access → Install unknown apps*.
3. Open the downloaded APK and tap **Install**. (Android may warn that
   the app is debug-signed/unverified — that is expected for this
   alpha; the source is here in `android/` + `crates/scholara-android`.)

ARM64 (`arm64-v8a`) phones/tablets, plus `x86_64` for emulators.

### iOS app — simulator build (unsigned)

`Scholara-ios-simulator-v0.1.0-alpha.11.zip` on the releases page is the
same UI as a SwiftUI app (`ios/`), built for the iOS Simulator. There
is no paid Apple Developer account behind this project, so there is
**no signed device build and no TestFlight** — the zip runs in Xcode's
Simulator on a Mac (unzip, then
`xcrun simctl install booted Scholara.app`), not on a physical iPhone.
It carries the same mobile v3 UI and an empty, persisted on-device
library (`library.json`); wiring it to the Rust core is future work
(see `ios/README.md`).

### From source (all platforms)

**Prerequisites:** Rust 1.85+ (`rustup`), C compiler, Git, and the
[PDFium](https://github.com/bblanchon/pdfium-binaries) shared library
(`libpdfium.so` on Linux, `pdfium.dll` on Windows, `libpdfium.dylib` on
macOS) — the PDF reader links against it at run time. The packaged builds
find it next to the executable, so this only matters for source builds.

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
# Linux source builds: point the loader at the PDFium lib folder.
# Packaged builds on every OS find PDFium next to the executable.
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
| Filter | Click `All Papers`, `Favorites`, `Unfiled`, or a collection (subcollections included); click several tags to filter by all of them, or switch `All`/`Any` next to `TAGS` |
| Sort | `Newest` / `Oldest` / `Year ↓` / `A–Z` in the list header |
| Star a paper | ★ in the inspector |
| Edit a note | The NOTES box in the inspector → **Save note** |
| Open a PDF | Click an attachment → it opens in the centre workspace |
| Add a PDF | **+ Add** → **Add a PDF** (identified from its first pages), or **+ Attach PDF** in the inspector to attach to the selected paper |
| New collection | **+** next to `COLLECTIONS` in the sidebar; **+** on a collection row makes a subcollection under it, **▾/▸** expands/collapses, and `rollup`/`own` switches the counts |
| Rename / delete a collection | **✎** / **✕** on the collection row |
| Review duplicates | **Duplicates** in the sidebar → remove the copies you do not want |
| Import from Zotero | **Import** in the top bar → point at `zotero.sqlite` and the storage folder |
| Change the theme | The gear in the top bar → **Settings → Appearance**, or type `Parchment` in the palette |
| Make a custom theme | **Settings → Appearance → Custom themes** → **New theme**, edit colours with live preview, **Save theme** |
| Back up / restore | **Settings → Backup**, or `scholara backup` / `scholara restore --yes` |
| Delete several papers | Tick the checkbox on each card → **Move N to trash** in the library header; Undo in the status line |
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

You can also make your own scheme in **Settings → Appearance → Custom
themes**: every colour role gets a hex field and a colour picker, the
window previews live, and low-contrast text/accent pairs warn with their
WCAG ratio. Themes export and import as small JSON files, from the
editor or with `scholara theme export|import` — see
[docs/THEMES.md](docs/THEMES.md).

**Backup** lives in Settings too, and on the CLI
(`scholara backup <file.zip>`, `scholara restore <file.zip> --yes`): one
zip with a consistent database snapshot, the settings, and every
referenced attachment. Restore validates the archive and keeps
timestamped safety copies of what it replaces — see
[docs/BACKUP.md](docs/BACKUP.md). Papers can be ticked in the library
list and moved to the trash together; the status line then offers Undo.

The library file defaults to `./library.sqlite`; override it with `--db <path>`
or `$SCHOLARA_DB`.

### CLI

| Command | What it does |
|---|---|
| `scholara add "TITLE" [--kind preprint\|journal_article\|book] [--year Y]` | Adds a paper |
| `scholara add --identifier <DOI\|arXiv ID\|ISBN\|PMID>` | Resolves metadata and attaches the legal open-access PDF |
| `scholara add --pdf <file.pdf>` | Identifies a PDF from its first pages, resolves, dedupes and attaches it (stub + file kept when identification fails) |
| `scholara list [--query Q] [--tag T]... [--tag-mode all\|any] [--collection ID] [--limit N]` | Lists papers as JSON (keyset pages); repeated `--tag` filters by several tags, `--collection` includes subcollections |
| `scholara delete <id> [<id>…]` | Moves papers to the trash (tombstone + op-log; restorable) |
| `scholara trash` / `restore <id>` / `delete-permanent <id>` / `empty-trash --yes` | Lists the trash, un-trashes a paper, purges one (trash-only), or purges all of it |
| `scholara backup <file.zip>` | Backs up database + settings + attachments to one zip (docs/BACKUP.md) |
| `scholara restore <file.zip> --yes` | Restores a backup, keeping timestamped safety copies |
| `scholara theme list\|apply <name>\|import <file>\|export <name> <file>\|delete <name>` | Built-in and custom colour themes (docs/THEMES.md) |
| `scholara export [--format biblatex\|bibtex\|ris\|csl-json\|csv] [--output FILE]` | Exports the library in an interchange format |
| `scholara cite --style apa\|mla\|chicago-author-date\|ieee\|vancouver [--html] [--bibliography] <ids...>` | Prints in-text citations (or bibliography entries) for papers |
| `scholara bibliography --style ieee [--html] [ids...]` | Prints a formatted bibliography (whole library when no ids) |
| `scholara import <file.bib\|file.ris\|file.json\|file.csv> [--format bibtex\|ris\|csl-json\|csv]` | Imports items (format guessed from the extension); duplicates already in the library are skipped, malformed CSV rows reported |
| `scholara collection create "NAME" [--parent ID]` | Creates a collection or subcollection (the flat `collection "NAME"` form still works) |
| `scholara collection list` / `rename <id> "NAME" [--parent ID\|--top-level]` / `delete <id>` | Lists the tree as JSON, renames/moves, or deletes (papers stay; subcollections move up) |
| `scholara serve [--socket PATH]` | Runs the IPC daemon in the foreground |
| `scholara search "TEXT" [--semantic] [--limit N]` | Searches the library; `--semantic` ranks by embedding similarity |
| `scholara sync <PATH> [--transport file\|folder\|git\|webdav\|s3] [--remote URL] [--branch B]` | Exchanges the op log (and, except on `file`, attachment files) with a peer or a group; the report counts `blobs_uploaded/downloaded/missing/rejected/skipped_too_large` |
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

Five places to meet — four in the app's **Sync** dialog, all five on the
command line:

| Transport | The group is | Good for |
|---|---|---|
| `file` | one JSONL file | handing a library over by hand |
| `folder` | a shared folder — a cloud drive, a sync folder, a network mount | a small group on Dropbox, OneDrive or Syncthing |
| `git` | a Git repository | a group working on a repository together |
| `webdav` | a WebDAV collection (Nextcloud, mod_dav…) | a group with a DAV server |
| `s3` | an S3-compatible bucket (AWS S3, Cloudflare R2, MinIO) | a group with object storage |

Attachment files ride beside the log on the folder, Git, WebDAV and S3
transports, in a content-addressed `blobs/` area: deduplicated by
hash, verified on receipt, capped at 100 MiB per file. The single
`file` exchange carries attachment rows only (embedding bytes would
break older peers), so those attachments show as not-downloaded
until a folder/Git/WebDAV/S3 sync fetches them; the sync report counts
uploaded/downloaded/missing/rejected blobs either way.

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
{"applied":3,"blobs_downloaded":1,"blobs_missing":0,"blobs_rejected":0,"blobs_skipped_too_large":0,"blobs_uploaded":0,"exported":2,"skipped":1,"transport":"git"}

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
on the device — the sidebar shows the group and syncs it with one click. The
app's Sync dialog covers file/folder/Git/WebDAV (with a Test connection
button); the WebDAV username is remembered, but the password is kept only
for the session — settings are plain JSON and there is no OS-keyring
integration yet, so it is never written to disk. S3/R2 is CLI/daemon today:

```bash
$ export SCHOLARA_S3_BUCKET=our-papers SCHOLARA_S3_PREFIX=group
$ export SCHOLARA_S3_REGION=auto   # R2; AWS wants the bucket's region
$ export SCHOLARA_S3_ACCESS_KEY_ID=… SCHOLARA_S3_SECRET_ACCESS_KEY=…
$ scholara --db library.sqlite sync . --transport s3 \
    --remote https://<account>.r2.cloudflarestorage.com
```

S3 keys come from the environment only (`SCHOLARA_S3_*` or the `AWS_*`
spellings) and are never stored; requests are SigV4-signed, path-style.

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
screenshots, then packages the AppImage. On tagged releases (or manual
dispatch) it also builds the Windows desktop ZIP and the macOS bundles
(Apple Silicon and Intel) and attaches every package to the release.

---

## Contributing

⭐ If this project helps you, a star ⭐ means a lot and helps others
find it — please star before merging, thank you! The Star Requirement
check verifies a public star from the PR author; see
[`CONTRIBUTING.md`](CONTRIBUTING.md) for how the gate works and when it
turns green. Looking for something to work on?
[`docs/FEATURE_GAP.md`](docs/FEATURE_GAP.md) maps what is missing
compared with Zotero, with good first areas marked.

1. Read [`AGENTS.md`](AGENTS.md) — crate boundaries, RAM discipline,
   and the verification gate are non-negotiable.
2. Read the relevant spec in [`docs/specs/`](docs/specs/) *before* touching a crate.
3. Small, tested PRs: `just verify-headless` must pass on Linux, Windows, and macOS (CI enforces this).
4. Rust edition 2024, `cargo fmt`, `clippy -D warnings`, tests for new behavior.

---

## Limitations & roadmap

This is an **alpha**, not production software:

- PDFium is a run-time shared library, not vendored into the source tree
  (it *is* bundled in the AppImage, the Windows ZIP and the macOS `.app`).
- The `#[gpui::test]` window tests (#15) cover opening the window on a
  seeded library, the command palette and the delete-confirmation dialog;
  interactive flows beyond those are still exercised mainly by the Xvfb
  smoke test in the `desktop` workflow.
- Duplicate detection groups by DOI and by normalised title; it does not yet
  compare author lists or publication years.
- The similarity search uses deterministic feature-hashed embeddings (384-dim
  int8). It needs no model and no network, but it matches words, not meaning:
  a paraphrase that shares no words with the query is not found.
- The `Year ↓` sort reads `COALESCE(year, 0)`, which is not indexed; it is
  the first thing that will slow down on a very large library.
- Feed settings, the retraction cache and the last-read PDF page do
  not travel through sync (the page is device-local by design).
  Favorites, reading status/priority, notes, highlights and
  attachments (rows everywhere, files on folder/Git/WebDAV/S3) do.
  Attachment blobs over 100 MiB sync their row only.
- Sync moves over the file, folder, Git, WebDAV and S3/R2 transports.
  The desktop Sync dialog has no S3 form yet (CLI/daemon only), and the
  WebDAV password is session-only until OS-keyring storage lands.
- MCP transport is stdio only; there is no Streamable HTTP transport yet.
  The server runs on `rmcp` 2.1 (MCP protocol `2025-11-25`).
- No plugin support yet — the
  parts of Zotero that are not a local-first library. The full gap list,
  with impact and effort for contributors, is in
  [`docs/FEATURE_GAP.md`](docs/FEATURE_GAP.md).

Roadmap order: neural embeddings →
plugin support. GitHub Releases publishing is done: a tagged build attaches
the AppImage, the Windows desktop ZIP, the macOS bundles and the CLI/daemon/MCP
tarballs automatically. Tracked in
[`CHANGELOG.md`](CHANGELOG.md) and the specs.

---

## License

Apache-2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
Clean-room implementation: no Zotero/Rotero (AGPL) code was used or referenced.
