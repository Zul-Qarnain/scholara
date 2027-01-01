# Scholara for iOS

A SwiftUI shell with **the mobile v3 design, identical to Android** —
hamburger + edge-swipe drawer, bottom navigation with centre Add,
library cards, inspector, command palette, settings, and the exact
Midnight / Parchment / Ink palettes from `crates/scholara-ui/src/theme.rs`
plus custom themes. See `docs/MOBILE_UI.md`.

## Status: honest limits

This app does **not** link the Rust core yet. Nothing here fakes that
integration:

- The library **starts empty**. Example papers load only from the
  explicitly labelled "Load example library (demo)" action in Settings.
- The library is the app's own persisted Codable file (`library.json`
  in Documents): papers, collections, saved searches, custom themes
  and the theme choice. Delete to Trash, restore, permanent delete
  and empty trash really mutate it, with confirmation and Undo.
- **Add by identifier** really fetches metadata (no API key):
  Crossref then OpenAlex for DOIs, the arXiv API for arXiv ids and
  10.48550/arXiv.* DOIs, Open Library then Google Books for ISBNs,
  PubMed for PMIDs. Duplicates are blocked on every normalised
  identifier key, including trashed papers; a failed fetch offers an
  explicit save-identifier-only fallback. Fetching a legal
  open-access PDF is still the Rust ingest crate's job and is not
  wired here. Manual add and BibTeX/RIS import (file picker or paste)
  work locally.
- **Backup** exports/imports the single-file backup zip (manifest +
  library.json + settings.json) through the file picker/share sheet,
  with a safety copy before restore. Android backups restore from
  their `library.json` entry.
- **Custom themes** are edited in-app (all 18 roles, hex + swatches,
  live preview, contrast warning) and import/export as JSON in the
  shape shared with Android.
- **Sync, feeds and PDF attachments** are labelled not available
  yet and show a dialog saying they are not wired on iOS yet, instead
  of pretending to work.
- **Update checks** are real: GitHub Releases, automatically at most
  once per 24 hours when the Settings toggle is on (default on), plus
  a manual Check for updates any time. iOS notifies and opens the
  release page — it never installs silently.
- The command palette searches titles and abstracts, the stand-in for
  the desktop's in-PDF search until the core is linked.
- CI builds an **unsigned simulator build** (`CODE_SIGNING_ALLOWED=NO`).
  There is no paid Apple Developer account, signing identity or TestFlight
  involved, so the `.app` runs in the iOS Simulator only and cannot be
  installed on a physical iPhone.

## TODO: Rust FFI core

Replace the Swift stand-in model (`Scholara/Models.swift`) with the real
crates, the way Android links them over JNI:

1. Build `scholara-db` / `scholara-ingest` / `scholara-sync` for
   `aarch64-apple-ios` and `aarch64-apple-ios-sim` and expose a small FFI
   surface (UniFFI, or a hand-written C ABI like the Android JNI bridge in
   `crates/scholara-android`).
2. Migrate the local `library.json` into the core's `library.sqlite`
   (or sync it) instead of keeping a phone-only store.
3. Wire sync, feeds and attachments to the core and delete the
   "not wired yet" dialogs.
4. Only then consider signing/TestFlight — that needs a paid Apple
   Developer account and is a maintainer decision, not a CI default.

## Build route

Hand-written Xcode project (`Scholara.xcodeproj/project.pbxproj`, object
version 56 / Xcode 14 compatibility) with a shared `Scholara` scheme, one
app target, no external dependencies, iOS 16+ deployment target, explicit
`Scholara/Info.plist`. This was chosen over XcodeGen (an extra tool to
install and pin in CI) and over a Swift Package app target (SwiftPM cannot
produce a standalone iOS app bundle on its own), so a plain
`xcodebuild -scheme Scholara` on a GitHub macOS runner is the whole build.

Locally, on a Mac with Xcode:

```sh
xcodebuild -project ios/Scholara.xcodeproj -scheme Scholara \
  -destination 'generic/platform=iOS Simulator' \
  CODE_SIGNING_ALLOWED=NO build
```

or just open `ios/Scholara.xcodeproj` in Xcode and run the `Scholara`
scheme on any iPhone simulator.

## CI and screenshots

`.github/workflows/ios.yml` runs on `v*` tags and manual dispatch: it
builds for the simulator on `macos-latest`, boots a simulator, installs and
launches the app, screenshots every screen, and uploads the zipped `.app`
plus the screenshots as artifacts. On a tag it also attaches the simulator
zip to the GitHub release (mirroring the Android publish job).

Screenshot routing is built into the app for CI and is **debug-only**
(release builds ignore it; it must never mutate a real library): set
`SCHOLARA_SCREEN` to `empty`, `drawer` (alias `sidebar`), `library`,
`details`, `delete`, `backup`, `theme-editor`, `add`, `import`,
`palette`, `search`, `queue`, `trash`, `select-all`, `settings`,
`settings-updates` or `doi` (really fetches the Attention Is All You
Need DOI into the demo library) — and optionally `SCHOLARA_THEME` to
`midnight`, `parchment` or `ink`, and `SCHOLARA_DEMO=1` to load the
labelled example library (the canonical 6 papers, identical to
Android) — as an environment variable, via simctl that is
`SIMCTL_CHILD_SCHOLARA_SCREEN=details xcrun simctl launch <udid> org.scholara.ios`,
or as a launch argument (`SCHOLARA_SCREEN=details`). Unset, the app opens
on the library in the remembered theme, as normal. CI asserts every
routed screenshot differs byte-wise from the library shot, so a route
that silently does nothing fails the job.

## Layout

- `Scholara/ScholaraApp.swift` — `@main` entry point.
- `Scholara/ContentView.swift` — shell: top bar, bottom navigation,
  drawer/overlay presentation, honest dialogs.
- `Scholara/LibraryView.swift` — library list + navigation drawer.
- `Scholara/DetailsView.swift` — inspector (details/edit, citation, notes,
  delete/trash/restore).
- `Scholara/OverlaysView.swift` — Add by identifier, import, command
  palette, settings, backup, custom-theme editor.
- `Scholara/Components.swift` — top bar, bottom navigation, shared controls.
- `Scholara/Theme.swift` — the three palettes (copied from `theme.rs`)
  plus custom themes, hex validation and contrast.
- `Scholara/Models.swift` — persisted library store, example library,
  backup zip, BibTeX/RIS import, identifier validation, screenshot
  routing. **This is the file the Rust FFI core replaces.**
- `Scholara/Assets.xcassets` — app icon, accent colour, and the Scholara
  logo copied from `assets/scholara-logo-transparent.png`.
