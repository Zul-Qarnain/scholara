# Spec 02: PDF Engine & Coordinate-Grounded Hybrid RAG (`scholara-pdf`, `scholara-ai`)

## Goals
- Define `trait PdfBackend` with default implementation backed by `pdfium-render`.
- Extract page text with exact normalized `[x0, y0, x1, y1]` bounding boxes.
- Chunk text hierarchically (respecting section headings, 300–500 tokens per chunk) and store in `chunks`, `chunks_fts`, and `chunks_vec` (`int8` quantized).
- Implement Reciprocal Rank Fusion (BM25 + int8 cosine KNN) returning `scholara://item/<id>/page/<n>?bbox=...` deep links.
- Implement a 32 MB hard-cap LRU `TileCache` for rendering PDF pages to RGBA bitmaps on demand.

## Acceptance Tests
1. Extract text and bboxes from `fixtures/sample_paper.pdf`; verify every chunk has valid `0.0..=1.0` coordinates.
2. Run hybrid search for both exact terms and semantic paraphrases; verify top-3 recall.
3. Render 20 pages sequentially through `TileCache`; assert cached byte size never exceeds 32 MB.
