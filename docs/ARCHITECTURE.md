# Scholara Architecture Overview

## Editions
- **Edition 1 (`scholara-headless`)**: Built from `crates/scholara-cli`. Bundles `scholara-d` (daemon), `scholara-mcp` (MCP server), `scholara-connector` (Browser/Word HTTP bridge), and CLI commands. Zero GPU/windowing dependencies. Target: **12–25 MB RSS**.
- **Edition 2 (`scholara-desktop`)**: Built from `crates/scholara-ui`. Native GPUI + `gpui-component` desktop app. Connects to `scholara-d` via IPC for mutations/events and reads `library.sqlite` in read-only WAL mode for 120 FPS virtualized scrolling. Target: **45–80 MB RSS** with 5 PDF tabs open.

## Data Flow
1. All mutations go through `scholara-core::AppEngine` inside `scholara-d`.
2. Every write appends an HLC entry to `op_log` in the same SQLite transaction as the table update.
3. `scholara-d` broadcasts a lightweight `DomainEvent` over `scholara-ipc` so all connected clients (GPUI, MCP, Browser Extension) stay synchronized in real time.
4. Heavy work (PDF text+bbox extraction, embedding generation, BLAKE3 hashing, sync) runs on a bounded `tokio` worker pool (`max_concurrency = 2`) to prevent RAM spikes.
