# Mobile UI v3 — one design on Android and iOS

Scholara's Android (`android/`) and iOS (`ios/`) apps share **one**
mobile interface: identical layout, labels and colour tokens on both
platforms, keeping the desktop identity (Midnight/Parchment/Ink,
Library/Collections/Saved Searches/Feeds/Tags/Group, the Details
inspector sections) adapted to a phone instead of copying the desktop
bar literally. Mobile v2 copied the desktop top bar and failed on a
real phone — the title wrapped ("Schola/ra"), the status-bar inset
left a black shade, the sidebar had no discoverable affordance, and a
seeded example library shipped as if it were the user's.

## Layout

- **Top bar:** ☰ hamburger (48dp/pt) + logo + `Scholara` on one line,
  ellipsised, minimum width 72, never wraps; icon actions ＋, ⌕ and ⋮
  overflow (Command palette, Import BibTeX/RIS, Sync, Backup,
  Settings). Every glyph is 24dp/pt in a 48dp/pt target, one optical
  baseline. Below 360dp/pt the search icon collapses into the
  overflow. No version subtitle in the bar — it lives in the drawer
  footer and Settings.
- **Bottom navigation:** Library (home) / Search / centre ＋ Add
  (52dp/pt accent circle, centred) / Queue / Settings, 64 +
  gesture-bar/home-indicator inset. Icon (24 in a 28 box) and label
  (12 in a 16 box) baselines align across tabs; the selected tab has
  a filled pill, so home is obvious and one tap away from Queue,
  Search, Settings and Details. Android Back from any non-home scope
  returns to Library before exiting.
- **Drawer:** edge-swipe or ☰, full-height (paints under the status
  and navigation bars, content padded clear of them), width
  min(85vw, 320), 16dp/pt radius on the free edge, shadow, scrim tap,
  swipe, ✕ or Back closes. Header is the library switcher
  (`My Library · local-first`); sections LIBRARY (All Papers,
  Favorites, Unfiled, Reading Queue, Trash, Duplicates, with counts),
  COLLECTIONS, SAVED SEARCHES, FEEDS, TAGS, GROUP; footer is
  Settings + version.
- **Library:** scope heading + count, Sort `Newest` / `Oldest` /
  `Year ↓` / `A–Z` chips (all exactly 40dp/pt tall, same padding),
  paper cards (title max 2 lines ellipsised, metadata 1 line, tags
  scroll horizontally, star/status never overlap text). Long-press
  starts multi-select, with Select all / Deselect all.
- **Details:** full-screen inspector — Details/Edit, Star, ABSTRACT,
  READING, TAGS, RELATED, CITATION, NOTES, ATTACHMENTS, Delete.
- **Empty first launch:** logo, "Your library is empty", Add by
  identifier / Import library (BibTeX/RIS) / Set up sync. No example
  papers ship; the demo library loads only from the explicitly
  labelled "Load example library (demo)" action in Settings.
- **Tablet:** ≥600dp/pt a permanent 240 drawer; ≥840dp/pt a details
  pane beside the list. Same components, no separate design language.

## Responsive rules

- Verify widths 320 / 360 / 390 / 412 / 430dp phones and 600 / 768 /
  840dp tablet/foldable; font scale 100% / 115% / 130% with no
  wrapping or clipping of titles, labels or buttons.
- Safe areas via platform insets only (WindowInsets on Android,
  safeAreaInsets on iOS): the status-bar and navigation-bar strips
  are painted the theme's bar colour in every theme (Midnight and
  Parchment alike — the alpha.9 black bars were the unpainted
  default window background showing through decor padding), with
  light/dark system icons per theme; cutout, gesture/3-button
  navigation and keyboard insets pad the shell, never hardcoded
  heights. Applied on every screen and on theme change.
- Touch targets ≥48dp/pt everywhere.
- Empty states for library, collection, search results, trash, queue.
- The logo is tinted with the theme's logo stroke — cream on
  Midnight/Ink, ink on Parchment — visible in every theme.

## Data, delete, backup, themes

- Each phone owns a writable library in app storage and is its only
  writer (the mobile edition of the single-writer rule): Android a
  SQLite file (`library.sqlite`, `LocalDb`), iOS a Codable
  `library.json`. Neither is the desktop `scholara-db` schema and
  neither pretends to be synced. Delete really moves rows to Trash;
  restore, permanent delete and empty trash really mutate the store,
  with confirmation and Undo. Add manually and BibTeX/RIS import
  (file picker or paste) write locally. Add-by-identifier really
  fetches metadata (no API key): Crossref then OpenAlex for DOIs,
  the arXiv API for arXiv ids and 10.48550/arXiv.* DOIs (DataCite,
  so Crossref 404s them), Open Library then Google Books for ISBNs,
  PubMed for PMIDs; pasted doi.org/arxiv.org/PubMed URLs normalise,
  duplicates are blocked by normalised identifier key (arXiv DOI ≡
  bare arXiv id), and a failed fetch offers an explicit
  save-identifier-only fallback. Group sync, feeds and PDF
  attachment storage still need the desktop core and say so.
- **Updates:** both apps check GitHub Releases
  (Zul-Qarnain/scholara, list endpoint so alpha prereleases count)
  at launch when the Settings "Automatically check for updates"
  toggle is on (persisted, default on), plus a manual Check for
  updates. A newer version asks first — never a silent install.
  Android downloads the APK asset, verifies size and SHA-256 digest
  when provided, walks the unknown-sources permission, and hands
  off to the system installer; iOS notifies and opens the release
  page.
- **Backup** is one zip: `manifest.json`
  (`{"format":"scholara-backup","version":1,...}`), the platform
  library payload (`library.sqlite` on Android, `library.json` on
  iOS), a `library.json` copy on Android so backups restore across
  platforms, and `settings.json` (theme choice, custom themes,
  notes, collections, saved searches). Entries are stored
  uncompressed so both platforms' readers handle the container.
  Restore validates the manifest, confirms, and writes a safety copy
  of the current state before replacing anything.
- **Custom themes:** Midnight/Parchment/Ink remain, plus user themes
  edited in-app (name, dark/light, hex + swatches for all 18 roles,
  live preview, hex validation, contrast warning). Import/export is
  exactly
  `{"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}`
  with roles `app_bg, panel_bg, bar_bg, card_bg, card_active_bg,
  border, text, text_muted, text_faint, accent, tag_bg, tag_text,
  button_bg, button_hover_bg, code_bg, logo_stroke, logo_badge_bg,
  on_accent` — the same shape on both platforms.

## Design tokens

Tokens are copied from `crates/scholara-ui/src/theme.rs`; that file is
the source of truth for the three builtins.

### Midnight (default, dark)

| Role | Hex |
| --- | --- |
| app background | `#0A1018` |
| panel | `#0E1622` |
| bar | `#0B131E` |
| card | `#141D2B` |
| card (active) | `#1E2C42` |
| border | `#1D2A3D` |
| text | `#E6EDF7` |
| text muted | `#8397B0` |
| text faint | `#5D708A` |
| accent | `#38BDF8` |
| tag background / text | `#153043` / `#7DD3FC` |
| button | `#1A2637` |
| code block | `#0B1220` |
| logo stroke / badge | `#F2E4D4` / `#16293B` |
| on accent | `#06121C` |

### Parchment (light) and Ink (dark)

Parchment: background `#F7EEE2`, panel `#F2E4D4`, bar `#ECDCC6`, card
`#FBF5EC`, active card `#E8D3B4`, border `#DCC6A5`, text `#2B2118`,
muted `#6B5A49`, faint `#947F68`, accent `#9A6333`, tag `#EADCC4` /
`#7A4F28`, button `#ECDFCA`, code `#F8F1E6`, logo `#1F2937` on
`#EADCC4`, on-accent `#FDF8F2`.

Ink: background `#14110E`, panel `#1B1713`, bar `#181410`, card
`#231E19`, active card `#352C23`, border `#342C23`, text `#F2E4D4`,
muted `#B9A58C`, faint `#8A7862`, accent `#D9A441`, tag `#3A2F1C` /
`#E8C789`, button `#2A231C`, code `#0F0D0B`, logo `#F2E4D4` on
`#2C241C`, on-accent `#241A08`.

Theme subtitles are the desktop ones: Midnight — "Blue-slate dark
theme · matches the app mockup"; Parchment — "Warm paper light theme
· the logo in ink"; Ink — "Warm dark theme · the logo in cream, gold
accent". The chosen theme is a per-device preference, like
`settings.json` on desktop.
