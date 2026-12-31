# Mobile UI — one design, same as desktop

Scholara's Android (`android/`) and iOS (`ios/`) apps share **one** user
interface, and that interface is the desktop interface
(`crates/scholara-ui`) stacked narrow — not a separate mobile design.
There is no bottom navigation bar, no floating action button, and no
platform-specific redesign: Android and iOS show the same screens, the
same labels in the same order, and the same colours. If a desktop element
changes, both mobile apps change with it.

## Layout mapping (desktop → mobile)

| Desktop | Mobile |
| --- | --- |
| Top bar: logo badge, `Scholara`, `v<version> · local-first · <theme>`, search field, `⌘K`, `+ Add`, `Import`, `Sync`, settings gear | Same top bar; the search field wraps to a second row. Same labels, same order. |
| Left sidebar: LIBRARY (All Papers, Favorites, Unfiled, Trash, Reading Queue, Duplicates, with counts), COLLECTIONS, SAVED SEARCHES, FEEDS, TAGS, GROUP | Slide-over drawer with identical sections, labels, order and counts. |
| Centre pane: `Library` tab chip, `Library · N papers`, Sort `Newest` / `Oldest` / `Year ↓` / `A–Z`, paper cards | Full-width list, identical header, sort control and cards. Selected card: accent border on the active-card background. |
| Right inspector: Details, title/authors/venue/DOI, Star, ABSTRACT, READING, TAGS, RELATED, CITATION (monospace BibLaTeX, copy buttons), NOTES, ATTACHMENTS, Delete | Full-screen Details with identical sections in identical order. |
| Add-by-identifier dialog, command palette (`⌘K`, IN PDFs + COMMANDS), Settings panel | Same dialog, palette and settings screens, same wording. |

## Design tokens

Tokens are copied from `crates/scholara-ui/src/theme.rs`; that file is the
source of truth. Radii stay small and desktop-like (6–8 px), separators
are 1 px hairlines in the border colour, and the accent is used sparingly
(selected card, primary action, active sort/theme).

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

Theme subtitles are the desktop ones: Midnight — "Blue-slate dark theme ·
matches the app mockup"; Parchment — "Warm paper light theme · the logo
in ink"; Ink — "Warm dark theme · the logo in cream, gold accent". The
chosen theme is a per-device preference, like `settings.json` on desktop.

## Data and honesty rules

- Android reads a real `library.sqlite` through the Rust core
  (`scholara-android` JNI bridge, read-only — the single-writer rule is
  untouched). iOS currently ships the same seeded example library in a
  Swift model; wiring it to the Rust core over FFI is tracked as future
  work in `ios/README.md`.
- Bundled example records are clearly fake placeholders on both platforms.
- Actions the mobile core cannot do yet (sync, import, fetching metadata)
  say so in the UI. Nothing fakes success.
