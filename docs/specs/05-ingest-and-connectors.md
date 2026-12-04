# Spec 05: Metadata Ingest, Translators & Ecosystem Bridges (`scholara-ingest`, `scholara-connector`)

## Goals
- Tier-1 native Rust metadata resolvers: DOI (CrossRef), arXiv API, OpenAlex, Semantic Scholar, PubMed, Unpaywall.
- Tier-2 lazy `rquickjs` sandbox executing Zotero JS Web Translators in-process with a minimal `ZU` shim; drop JS runtime after 30s idle.
- `scholara-connector` (`axum` on `127.0.0.1:21984`, bearer-token protected) serving:
  - Browser Extension (Manifest V3) one-click paper & PDF save.
  - Word Add-in taskpane + LaTeX/Typst live `.bib`/`.yml` file watcher.

## Acceptance Tests
1. Mock HTTP tests for CrossRef, arXiv, and OpenAlex resolvers returning normalized `Item` structs.
2. Verify `rquickjs` runtime is not allocated at daemon startup and drops cleanly after idle timeout.
