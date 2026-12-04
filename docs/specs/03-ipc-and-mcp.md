# Spec 03: Local IPC Daemon & MCP Server (`scholara-ipc`, `scholara-mcp`, `scholara-cli`)

## Goals
- Local Unix domain socket (`/tmp/scholara-<uid>.sock` or `$XDG_RUNTIME_DIR/scholara.sock`) / Windows Named Pipe carrying length-prefixed JSON-RPC 2.0 requests and server-pushed `DomainEvent` notifications.
- `scholara-mcp` built with `rmcp` supporting `stdio` (default) and Streamable HTTP (`127.0.0.1:21985/mcp` with bearer token).
- Implement all 8 MCP tools: `search_library`, `get_item`, `get_paper_chunks`, `add_paper`, `create_annotation`, `export_bibliography`, `get_citation_graph`, `compare_papers`.

## Acceptance Tests
1. Start `scholara-d` in a temp directory, connect two IPC clients simultaneously, mutate via client A, and assert client B receives the `DomainEvent` within 50ms.
2. Pipe MCP `initialize`, `tools/list`, and `tools/call(search_library)` over `stdio` and assert valid JSON-RPC responses with `scholara://` deep links.
