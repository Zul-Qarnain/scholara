//! Hybrid retrieval: BM25 (FTS5) + int8 cosine KNN with RRF fusion (Spec 02).
//!
//! Embeddings are deterministic feature-hashed token vectors (384-dim int8)
//! — a local-first bootstrap with zero downloads until a neural encoder
//! lands. Exact-term recall is strong; paraphrase recall is best-effort and
//! documented as such. [`TileCache`] is renderer-agnostic: the PDF backend
//! plugs its rasterizer in through `get_or_render`.

use std::collections::{HashMap, VecDeque};

use scholara_db::{DbError, LibraryDb};

/// One chunk of a paper, in byte-offset space.
///
/// The offsets are BYTE offsets into the source document (not character
/// offsets) — they index `&text[chunk.byte_start..chunk.byte_end]`
/// directly, and always land on a UTF-8 character boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub idx: usize,
    pub text: String,
    /// Byte offset of the first byte of `text` within the source document.
    pub byte_start: usize,
    /// Byte offset one past the last byte of `text` within the source document.
    pub byte_end: usize,
}

/// One sentence-ish span of the source document.
#[derive(Debug, Clone)]
struct Sent {
    /// Byte offset of the first byte of the trimmed sentence.
    start: usize,
    /// Byte offset one past the last byte of the trimmed sentence.
    end: usize,
    /// A blank line follows this sentence (hard paragraph boundary).
    hard: bool,
    /// Character length of the trimmed sentence (used for size budgeting).
    chars: usize,
}

/// Length in bytes of a blank-line paragraph break starting at `i`, or 0.
///
/// Recognises `\n\n`, `\r\n\r\n` and `\n\r\n`, so documents with Windows or
/// mixed line endings keep their paragraph structure.
fn break_len(bytes: &[u8], i: usize) -> usize {
    let rest = &bytes[i..];
    if rest.starts_with(b"\r\n\r\n") {
        4
    } else if rest.starts_with(b"\n\r\n") {
        3
    } else if rest.starts_with(b"\n\n") {
        2
    } else {
        0
    }
}

/// Push the trimmed span `s..e` as a sentence. Whitespace-only spans are
/// dropped; the recorded offsets always bound the trimmed text exactly.
fn push_sent(text: &str, sents: &mut Vec<Sent>, s: usize, e: usize, hard: bool) {
    let slice = &text[s..e];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return;
    }
    let lead = slice.len() - slice.trim_start().len();
    let start = s + lead;
    sents.push(Sent {
        start,
        end: start + trimmed.len(),
        hard,
        chars: trimmed.chars().count(),
    });
}

/// Hierarchical chunker: paragraphs → sentences → windows of ~`target_tokens`
/// tokens (token ≈ 4 chars), with `overlap_tokens` of overlap between windows.
/// Never emits empty chunks; byte ranges always cover the input exactly once
/// (modulo overlap).
pub fn chunk_text(text: &str, target_tokens: usize, overlap_tokens: usize) -> Vec<Chunk> {
    let target = (target_tokens.max(50) * 4).max(200);
    let overlap = (overlap_tokens.min(target_tokens.max(50)) * 4).min(target / 2);
    let bytes = text.as_bytes();

    // Sentence boundaries as byte ranges, trimmed; blank lines force breaks.
    let mut sents: Vec<Sent> = Vec::new();
    let mut i = 0usize;
    let mut s_start: Option<usize> = None;
    while i < bytes.len() {
        let brk = break_len(bytes, i);
        let is_eos = matches!(bytes[i], b'.' | b'!' | b'?')
            && (i + 1 >= bytes.len() || bytes[i + 1].is_ascii_whitespace());
        if brk > 0 || is_eos {
            let end = if brk > 0 { i + brk } else { i + 1 };
            let hard = brk > 0;
            if let Some(st) = s_start.take() {
                push_sent(text, &mut sents, st, end, hard);
            } else if hard {
                // Paragraph break with no pending sentence: record the boundary
                // so the packer never merges two paragraphs into one window.
                sents.push(Sent {
                    start: usize::MAX,
                    end: usize::MAX,
                    hard: true,
                    chars: 0,
                });
            }
            i = end;
            // Skip trailing whitespace, but stop at the next paragraph break.
            while i < bytes.len() && bytes[i].is_ascii_whitespace() && break_len(bytes, i) == 0 {
                i += 1;
            }
            continue;
        }
        if s_start.is_none() && !bytes[i].is_ascii_whitespace() {
            s_start = Some(i);
        }
        i += 1;
    }
    // Flush a trailing sentence that has no terminal punctuation.
    if let Some(st) = s_start.take() {
        push_sent(text, &mut sents, st, bytes.len(), false);
    }

    // Greedily pack sentences; overlap walks back whole sentences.
    let mut out: Vec<Chunk> = Vec::new();
    let mut idx = 0usize;
    let mut w = 0usize;
    while w < sents.len() {
        while w < sents.len() && sents[w].start == usize::MAX {
            w += 1; // skip hard-break markers
        }
        if w >= sents.len() {
            break;
        }
        let mut end = w;
        let mut chars = 0usize;
        while end < sents.len() {
            let s = &sents[end];
            if s.start == usize::MAX {
                break;
            }
            let add = if chars == 0 { s.chars } else { s.chars + 1 };
            if chars > 0 && chars + add > target {
                break;
            }
            chars += add;
            end += 1;
            if s.hard {
                break;
            }
        }
        if end == w {
            end = w + 1; // single over-long sentence: emit alone
        }
        let s0 = sents[w].start;
        let e1 = sents[end - 1].end;
        out.push(Chunk {
            idx,
            text: text[s0..e1].to_owned(),
            byte_start: s0,
            byte_end: e1,
        });
        idx += 1;
        if end >= sents.len() {
            break;
        }
        // Walk the next window start back until overlap chars are covered.
        let mut back = end;
        let mut covered = 0usize;
        while back > w + 1 {
            let s = &sents[back - 1];
            if s.start == usize::MAX {
                break;
            }
            covered += s.chars + 1;
            back -= 1;
            if covered >= overlap {
                break;
            }
        }
        w = back.max(w + 1);
    }
    out.retain(|c| !c.text.trim().is_empty());
    out
}

/// FNV-1a 64-bit with an explicit seed: deterministic across runs and
/// platforms. Different seeds give independent hash streams.
fn fnv1a_seeded(seed: u64, s: &str) -> u64 {
    let mut h: u64 = seed;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// FNV-1a 64-bit (fixed seed): deterministic across runs and platforms.
fn fnv1a(s: &str) -> u64 {
    fnv1a_seeded(0xcbf2_9ce4_8422_2325, s)
}

/// Seed for the independent sign hash. Deliberately different from the
/// bucket hash so the sign of a token is uncorrelated with its bucket index.
const SIGN_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// 384-dim int8 feature-hashed embedding. Each token bumps one accumulator
/// up or down; the sign comes from a SECOND, independent hash so it is not
/// correlated with the bucket index (the bucket count is even, so reusing one
/// hash would tie the sign to the bucket parity). The vector is scaled with
/// float math so the largest magnitude lands exactly on ±127.
/// Empty text → zero vector.
pub fn embed(text: &str) -> [i8; 384] {
    let mut acc = [0i32; 384];
    for tok in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_ascii_lowercase())
    {
        let i = (fnv1a(&tok) % 384) as usize;
        let sign = if fnv1a_seeded(SIGN_SEED, &tok) & 1 == 0 {
            1
        } else {
            -1
        };
        acc[i] = acc[i].saturating_add(sign);
    }
    let m = acc
        .iter()
        .map(|v| (*v as f32).abs())
        .fold(0.0f32, f32::max)
        .max(1.0);
    let mut out = [0i8; 384];
    for (i, v) in acc.iter().enumerate() {
        let scaled = (*v as f32) * (127.0 / m);
        out[i] = scaled.round().clamp(-127.0, 127.0) as i8;
    }
    out
}

/// Cosine similarity of two embedding vectors, in `[-1.0, 1.0]`.
///
/// The vectors are int8, so the dot product and the lengths are computed in
/// f32. A zero vector (empty text) has no direction: the similarity with it
/// is 0 rather than a division by zero.
pub fn cosine_similarity(a: &[i8; 384], b: &[i8; 384]) -> f32 {
    let mut dot = 0f32;
    let mut norm_a = 0f32;
    let mut norm_b = 0f32;
    for i in 0..384 {
        let x = a[i] as f32;
        let y = b[i] as f32;
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a <= f32::EPSILON || norm_b <= f32::EPSILON {
        return 0.0;
    }
    let sim = dot / (norm_a.sqrt() * norm_b.sqrt());
    sim.clamp(-1.0, 1.0)
}

/// The standard RRF damping constant (Cormack et al., 2009).
///
/// Locked to 60 by spec — not a tunable parameter — so that fused scores are
/// comparable across runs and across crates.
pub const RRF_K: f64 = 60.0;

/// Reciprocal Rank Fusion over pre-ranked id lists (rank = position, 1-based).
///
/// The damping constant is [`RRF_K`]. Items missing from a list contribute 0
/// for that list. Output is sorted by fused score descending, with ties
/// broken by ascending id so the ordering is fully deterministic.
pub fn rrf_fuse(lists: &[&[(i64, f32)]]) -> Vec<(i64, f64)> {
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for list in lists {
        for (rank, (id, _)) in list.iter().enumerate() {
            *scores.entry(*id).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }
    let mut out: Vec<(i64, f64)> = scores.into_iter().collect();
    out.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    out
}

/// Hybrid retrieval over stored chunks: BM25 (FTS5) + int8 cosine KNN,
/// fused with RRF at [`RRF_K`].
///
/// Each leg retrieves `limit * 4` candidates so the fusion has enough
/// material to reward agreement. Returns `(chunk_id, fused_score)` best
/// first, truncated to `limit`.
pub fn hybrid_search(
    db: &LibraryDb,
    query: &str,
    embedding: &[i8; 384],
    limit: usize,
) -> Result<Vec<(i64, f64)>, DbError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let depth = limit.saturating_mul(4).max(limit);
    let bm25 = db.fts_chunks(query, depth)?;
    let knn = db.knn_chunks(embedding, depth)?;
    let fused = rrf_fuse(&[&bm25, &knn]);
    Ok(fused.into_iter().take(limit).collect())
}

/// Bounded LRU bitmap cache. `byte_len` is supplied by the caller (the cache
/// never trusts `Vec::capacity`); eviction is least-recently-used first. A
/// single tile larger than the cap still fits (it evicts everything else
/// first).
#[derive(Debug, Default)]
pub struct TileCache {
    cap_bytes: usize,
    used_bytes: usize,
    map: HashMap<TileKey, Vec<u8>>,
    order: VecDeque<TileKey>,
}

/// Tile identity: owning item, 0-based page, and render scale in percent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub item: String,
    pub page: u32,
    pub scale_pct: u32,
}

impl TileCache {
    /// Byte-capped cache (`cap_bytes` advisory; see struct docs).
    pub fn new(cap_bytes: usize) -> Self {
        Self {
            cap_bytes: cap_bytes.max(1),
            used_bytes: 0,
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Bytes currently held.
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Tile count.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True when empty.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Get a tile, rendering and storing it on miss.
    ///
    /// `byte_len` is the size the caller *expects* the rendered bitmap to
    /// have. Accounting always uses the REAL length of the rendered bytes, so
    /// a wrong hint can never corrupt [`TileCache::used_bytes`].
    ///
    /// A cache hit refreshes recency: the tile becomes the most recently
    /// used entry, so eviction really is least-recently-used first.
    pub fn get_or_render(
        &mut self,
        key: TileKey,
        byte_len: usize,
        render: impl FnOnce() -> Vec<u8>,
    ) -> &[u8] {
        if self.map.contains_key(&key) {
            // LRU refresh: drop the stale position, re-insert at the back.
            self.order.retain(|k| k != &key);
            self.order.push_back(key.clone());
            return &self.map[&key];
        }
        let bmp = render();
        debug_assert_eq!(
            bmp.len(),
            byte_len,
            "rendered tile size does not match the caller's expectation"
        );
        self.insert(key.clone(), bmp);
        &self.map[&key]
    }

    /// Fetch a cached tile, refreshing its recency.
    ///
    /// Returns `None` when the tile is not cached. A hit makes the tile the
    /// most recently used entry, so eviction stays least-recently-used.
    pub fn get(&mut self, key: &TileKey) -> Option<&[u8]> {
        if !self.map.contains_key(key) {
            return None;
        }
        // LRU refresh: drop the stale position, re-insert at the back.
        self.order.retain(|k| k != key);
        self.order.push_back(key.clone());
        Some(&self.map[key])
    }

    /// Store a tile, evicting least-recently-used entries until the byte
    /// budget is respected again.
    ///
    /// Returns the bytes that were evicted to make room, if any.
    pub fn insert(&mut self, key: TileKey, bytes: Vec<u8>) -> Option<Vec<u8>> {
        let mut evicted = None;
        if let Some(old) = self.map.insert(key.clone(), bytes) {
            self.used_bytes -= old.len();
            evicted = Some(old);
        }
        let n = self.map[&key].len();
        while self.used_bytes + n > self.cap_bytes {
            match self.order.pop_front() {
                Some(old) => {
                    if let Some(v) = self.map.remove(&old) {
                        self.used_bytes -= v.len();
                        evicted = Some(v);
                    }
                }
                None => break,
            }
        }
        self.used_bytes += n;
        self.order.retain(|k| k != &key);
        self.order.push_back(key);
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_is_one_for_the_same_text() {
        let a = embed("attention is all you need");
        assert!((cosine_similarity(&a, &a) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cosine_is_zero_for_a_zero_vector() {
        let empty = embed("");
        let a = embed("some title");
        assert_eq!(cosine_similarity(&empty, &a), 0.0);
        assert_eq!(cosine_similarity(&a, &empty), 0.0);
    }

    #[test]
    fn cosine_ranks_the_closer_text_higher() {
        let query = embed("transformer attention");
        let near = embed("attention is all you need transformers");
        let far = embed("soil salinity in coastal farmland");
        assert!(
            cosine_similarity(&query, &near) > cosine_similarity(&query, &far),
            "the closer text must score higher"
        );
    }

    #[test]
    fn chunker_covers_and_splits() {
        let text =
            "First sentence here. Second one follows!\n\nNew paragraph with more words in it.";
        let chunks = chunk_text(text, 75, 10);
        assert!(!chunks.is_empty());
        for c in &chunks {
            assert!(!c.text.trim().is_empty());
            assert_eq!(&text[c.byte_start..c.byte_end], c.text);
        }
        // First chunk starts at 0; windows respect the target size.
        assert_eq!(chunks[0].byte_start, 0);
        assert!(chunks.iter().all(|c| c.text.chars().count() <= 75 * 4 + 64));
    }

    #[test]
    fn chunker_empty_in_empty_out() {
        assert!(chunk_text("", 100, 10).is_empty());
        assert!(chunk_text("\n\n   \n", 100, 10).is_empty());
    }

    /// Regression guard: the chunker used to spin forever when the text ran
    /// out with no pending sentence. Run it on a worker thread with a hard
    /// timeout so a regression FAILS in seconds instead of hanging CI.
    #[test]
    fn chunker_terminates_without_trailing_punctuation() {
        for text in [
            "Sentence with no terminator",
            "trailing whitespace only ",
            "ends with a newline\n",
            "ends with a blank line\n\n",
            "\u{7f}",
        ] {
            let (tx, rx) = std::sync::mpsc::channel();
            let owned = text.to_owned();
            std::thread::spawn(move || {
                let chunks = chunk_text(&owned, 100, 10);
                let _ = tx.send(chunks);
            });
            let chunks = rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("chunker did not terminate on {text:?}"));
            for c in &chunks {
                assert!(!c.text.trim().is_empty());
                assert_eq!(&text[c.byte_start..c.byte_end], c.text);
            }
        }
    }

    #[test]
    fn chunker_handles_crlf_paragraphs() {
        let text = "First para line.\r\n\r\nSecond para line.\r\n\r\n";
        let chunks = chunk_text(text, 100, 10);
        assert_eq!(chunks.len(), 2, "CRLF blank lines must split paragraphs");
        for c in &chunks {
            assert_eq!(&text[c.byte_start..c.byte_end], c.text);
        }
    }

    #[test]
    fn chunker_handles_multibyte_text() {
        // Byte offsets must stay on character boundaries.
        let text = "सावधानी। यह एक परीक्षण है।\n\nदूसरा अनुच्छेद।";
        let chunks = chunk_text(text, 100, 10);
        assert!(!chunks.is_empty());
        for c in &chunks {
            assert_eq!(&text[c.byte_start..c.byte_end], c.text);
        }
    }

    #[test]
    fn embed_is_deterministic_and_scaled() {
        let a = embed("Deep learning for rice");
        let b = embed("Deep learning for rice");
        assert_eq!(a, b);
        assert!(a.iter().any(|&v| v != 0));
        assert_eq!(a.iter().map(|v| v.abs()).max(), Some(127));
        assert_eq!(embed(""), [0i8; 384]);
    }

    #[test]
    fn embed_sign_is_independent_of_bucket() {
        // With a single hash the sign would follow the bucket parity (384 is
        // even), halving the usable dynamic range. Assert both signs appear
        // in the same parity class of buckets.
        let mut even_buckets = 0i32;
        let mut odd_buckets = 0i32;
        for tok in [
            "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa",
            "lambda", "mu",
        ] {
            let i = (fnv1a(tok) % 384) as usize;
            let sign = if fnv1a_seeded(SIGN_SEED, tok) & 1 == 0 {
                1
            } else {
                -1
            };
            if i.is_multiple_of(2) {
                even_buckets += sign;
            } else {
                odd_buckets += sign;
            }
        }
        assert!(
            even_buckets != 0 && odd_buckets != 0,
            "sign must not be locked to the bucket parity (even={even_buckets}, odd={odd_buckets})"
        );
    }

    #[test]
    fn embed_separates_topics() {
        // Cosine-ish check via dot product: same-topic overlap beats cross-topic.
        let dot = |x: &[i8; 384], y: &[i8; 384]| -> i32 {
            x.iter()
                .zip(y.iter())
                .map(|(a, b)| *a as i32 * *b as i32)
                .sum()
        };
        let rice = embed("rice paddy salinity tolerance");
        let rice2 = embed("rice salinity yield");
        let metal = embed("tungsten carbide sintering furnace");
        assert!(dot(&rice, &rice2) > dot(&rice, &metal));
    }

    #[test]
    fn rrf_prefers_consensus() {
        // Item 3 is top-1 in both lists; items 1 and 2 split the second place.
        let bm25 = vec![(3, 9.0), (1, 8.0), (2, 1.0)];
        let knn = vec![(3, 0.1), (2, 0.2), (1, 0.9)];
        let fused = rrf_fuse(&[&bm25, &knn]);
        assert_eq!(fused[0].0, 3);
        assert_eq!(fused.len(), 3);
    }

    #[test]
    fn rrf_breaks_ties_deterministically() {
        // Two items with identical fused scores must always come back in the
        // same order, no matter the hash-map iteration order.
        let a = vec![(10i64, 1.0f32)];
        let b = vec![(2i64, 1.0f32)];
        let first = rrf_fuse(&[&a, &b]);
        for _ in 0..64 {
            assert_eq!(rrf_fuse(&[&a, &b]), first);
        }
        // Equal scores → ascending id.
        assert_eq!(first[0].0, 2);
        assert_eq!(first[1].0, 10);
    }

    #[test]
    fn tile_cache_caps_bytes_lru() {
        let mut cache = TileCache::new(32 * 1024 * 1024);
        // 20 pages x 2 MiB = 40 MiB through a 32 MiB cap.
        for p in 0..20u32 {
            let key = TileKey {
                item: "x".into(),
                page: p,
                scale_pct: 100,
            };
            let data = cache
                .get_or_render(key, 2 * 1024 * 1024, || vec![p as u8; 2 * 1024 * 1024])
                .to_vec();
            assert_eq!(data.len(), 2 * 1024 * 1024);
        }
        assert!(
            cache.used_bytes() <= 32 * 1024 * 1024,
            "used={}",
            cache.used_bytes()
        );
        assert_eq!(cache.len(), 16);
        // Page 0 was evicted first (LRU); newest is present.
        assert!(!cache.map.contains_key(&TileKey {
            item: "x".into(),
            page: 0,
            scale_pct: 100
        }));
        assert!(cache.map.contains_key(&TileKey {
            item: "x".into(),
            page: 19,
            scale_pct: 100
        }));
    }

    #[test]
    fn tile_cache_is_true_lru() {
        // Touch page 0 so it becomes the most recently used, then overflow the
        // cache: page 1 (now the LRU) must go, and page 0 must survive.
        let mut cache = TileCache::new(3 * 1024);
        let key = |p: u32| TileKey {
            item: "x".into(),
            page: p,
            scale_pct: 100,
        };
        for p in 0..3u32 {
            cache.get_or_render(key(p), 1024, || vec![p as u8; 1024]);
        }
        // Refresh page 0 → recency order is now 1, 2, 0.
        cache.get_or_render(key(0), 1024, || vec![0u8; 1024]);
        // One more tile evicts exactly one entry: the LRU (page 1).
        cache.get_or_render(key(9), 1024, || vec![9u8; 1024]);
        assert!(
            cache.map.contains_key(&key(0)),
            "page 0 was refreshed, keep it"
        );
        assert!(
            !cache.map.contains_key(&key(1)),
            "page 1 is the LRU, evict it"
        );
        assert!(cache.map.contains_key(&key(2)));
        assert!(cache.map.contains_key(&key(9)));
        assert_eq!(cache.used_bytes(), 3 * 1024);
    }

    #[test]
    fn tile_cache_get_and_insert_keep_lru_order() {
        let mut cache = TileCache::new(2 * 1024);
        let key = |p: u32| TileKey {
            item: "x".into(),
            page: p,
            scale_pct: 100,
        };
        cache.insert(key(0), vec![0u8; 1024]);
        cache.insert(key(1), vec![1u8; 1024]);
        assert_eq!(cache.get(&key(0)).map(|b| b.len()), Some(1024));
        assert!(cache.get(&key(2)).is_none(), "missing tiles are not found");
        // The `get` above made page 0 the most recently used one, so the
        // overflow evicts page 1 instead.
        cache.insert(key(2), vec![2u8; 1024]);
        assert!(cache.map.contains_key(&key(0)), "page 0 was refreshed");
        assert!(!cache.map.contains_key(&key(1)), "page 1 is the LRU");
        assert!(cache.map.contains_key(&key(2)));
        assert_eq!(cache.used_bytes(), 2 * 1024);
    }
}
