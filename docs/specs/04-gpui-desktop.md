# Spec 04: Native GPUI Desktop Reader (`scholara-ui`)

## Goals
- 3-pane dockable layout using `gpui-component` (Collections sidebar, Tabbed Workspace, Inspector + AI Chat).
- Virtualized Library Table fed by keyset-paginated read-only SQLite queries.
- Native GPU PDF Viewport painting `RenderImage` tiles from `scholara-pdf`'s 32 MB LRU cache; evict inactive tabs to 0 MB.
- Clickable `scholara://item/<id>/page/<n>?bbox=...` links in AI chat and annotations that jump to the page and flash the bbox.
- Command Palette (`Cmd+K` / `Ctrl+K`) for instant paper search, citation copy, and navigation.

## Acceptance Tests
1. `#[gpui::test]` verifies command palette open/search, tab switching, and IPC event reactivity.
2. Manual/CI RAM check: open 5 PDF tabs in a 10k-item library and verify RSS stays under 80 MB.
