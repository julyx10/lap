//! In-memory embedding index for semantic search (audit 3.1-A/B).
//!
//! A (default, exact): all embeddings cached in a flat f32 arena so queries never
//! re-read 2KB blobs from SQLite (arm E showed the blob transfer dominates: 578k
//! rows = 4.7s, almost all cache misses). Scoring stays the exact 8-lane cosine.
//!
//! B (opt-in via `ImageSearchParams.ann`): an HNSW graph over the same arena
//! preselects candidates before exact scoring. Approximate — recall is measured
//! in tests (`ann_recall_against_exact`), never trusted blindly.
//!
//! Lifecycle: lazily loaded in a background thread on first search; `update_embedding`
//! feeds upserts (same-dim overwrite in place, dim change appends + tombstones);
//! file deletion is caught by a cheap `COUNT(*)` drift check that schedules a
//! background reload; ghosts in a stale snapshot are dropped by the detail stage
//! (get_files_by_ids only returns live rows).
//!
//! Exactness window: ids upserted while a load/reload is in flight are queued as
//! `pending` and folded into the snapshot (and the graph) before it goes live, so
//! a live snapshot never misses an embedding that reached the DB. Value
//! replacements that arrive while loaded update the arena in place; the graph is
//! distance-stale for them until the next drift rebuild — recorded, not exact.
//! hnsw_rs clones inserted vectors, so `Hnsw<'static, f32, _>` is safe to store.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use hnsw_rs::prelude::{DistCosine, Hnsw};

const HNSW_M: usize = 16;
const HNSW_EF_CONSTRUCTION: usize = 16;
const HNSW_EF_SEARCH: usize = 200;
/// Candidates requested from HNSW per query. Large enough to cover the
/// "every hit above an unknown threshold" contract at library scale; exact
/// scoring + threshold filter runs over them afterwards.
const HNSW_QUERY_K: usize = 2048;
/// Reload the whole index in the background when the live embedding count drifts
/// from the cached count by more than this (deletions are not hookable).
const STALE_RELOAD_MIN: usize = 64;
const STALE_RELOAD_RATIO: f64 = 0.01;

static INDEX: OnceLock<Arc<EmbeddingIndex>> = OnceLock::new();

pub(crate) fn global() -> &'static EmbeddingIndex {
    &INDEX.get_or_init(|| Arc::new(EmbeddingIndex::new()))
}

struct IndexInner {
    ids: Vec<i64>,
    /// Segment length per slot, 0 = tombstone (superseded by a newer segment).
    dims: Vec<u32>,
    /// Segment i lives at arena[offs[i]..offs[i] + dims[i]].
    offs: Vec<u64>,
    arena: Vec<f32>,
    by_id: HashMap<i64, u32>,
    hnsw: Option<Hnsw<'static, f32, DistCosine>>,
}

pub(crate) struct IndexSnapshot<'i> {
    inner: std::sync::RwLockReadGuard<'i, IndexInner>,
}

impl IndexSnapshot<'_> {
    pub(crate) fn hnsw(&self) -> Option<&Hnsw<'static, f32, DistCosine>> {
        self.inner.hnsw.as_ref()
    }

    pub(crate) fn segment_slice(&self, seg: u32) -> &[f32] {
        slice_of(&self.inner, seg)
    }

    pub(crate) fn id_at(&self, seg: usize) -> i64 {
        self.inner.ids[seg]
    }

    pub(crate) fn segment_count(&self) -> usize {
        self.inner.ids.len()
    }
}

#[derive(PartialEq)]
enum LoadPhase {
    /// No load running; ensure_loaded may start one.
    Idle,
    /// A loader thread is building a snapshot; upserts queue as pending.
    Loading,
}

pub(crate) struct EmbeddingIndex {
    inner: RwLock<IndexInner>,
    ready: AtomicBool,
    phase: Mutex<(LoadPhase, Vec<i64>)>,
}

impl EmbeddingIndex {
    fn new() -> Self {
        Self {
            inner: RwLock::new(IndexInner {
                ids: Vec::new(),
                dims: Vec::new(),
                offs: Vec::new(),
                arena: Vec::new(),
                by_id: HashMap::new(),
                hnsw: None,
            }),
            ready: AtomicBool::new(false),
            phase: Mutex::new((LoadPhase::Idle, Vec::new())),
        }
    }

    /// Kick off the background load once per process (and for drift reloads).
    /// Queries fall back to the SQL path until the snapshot goes live.
    pub(crate) fn ensure_loaded(&self) {
        {
            let mut phase = self.phase.lock().unwrap();
            if phase.0 == LoadPhase::Loading {
                return;
            }
            phase.0 = LoadPhase::Loading;
        }
        // The loader thread needs 'static ownership: the production instance
        // always lives behind the OnceLock Arc (tests never spawn the loader).
        let this = Arc::clone(INDEX.get().expect("embedding index not initialized"));
        let spawned = std::thread::Builder::new()
            .name("embedding-index-load".into())
            .spawn(move || this.run_load());
        if spawned.is_err() {
            let mut phase = self.phase.lock().unwrap();
            phase.0 = LoadPhase::Idle;
        }
    }

    fn run_load(&self) {
        let result = (|| -> Result<(), String> {
            let conn = crate::t_sqlite::open_conn()?;
            let mut stmt = conn
                .prepare("SELECT id, embeds FROM afiles WHERE embeds IS NOT NULL")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                })
                .map_err(|e| e.to_string())?;

            let mut inner = IndexInner {
                ids: Vec::new(),
                dims: Vec::new(),
                offs: Vec::new(),
                arena: Vec::new(),
                by_id: HashMap::new(),
                hnsw: None,
            };
            for row in rows {
                let (id, blob) = row.map_err(|e| e.to_string())?;
                if blob.len() / 4 > 0 && blob.len() % 4 == 0 {
                    append_segment(&mut inner, id, &blob);
                }
            }

            // Fold in everything upserted while this load was in flight, then
            // clear the pending queue under the phase lock (upserts that arrive
            // after this point go straight into the live snapshot).
            let pending: Vec<i64> = {
                let mut phase = self.phase.lock().unwrap();
                std::mem::take(&mut phase.1)
            };
            if !pending.is_empty() {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT id, embeds FROM afiles WHERE id IN ({})"
                        , pending.iter().map(|_| "?").collect::<Vec<_>>().join(",")
                    ))
                    .map_err(|e| e.to_string())?;
                let params: Vec<i64> = pending.clone();
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                    })
                    .map_err(|e| e.to_string())?;
                for row in rows {
                    let (id, blob) = row.map_err(|e| e.to_string())?;
                    if blob.len() / 4 > 0 && blob.len() % 4 == 0 {
                        append_segment(&mut inner, id, &blob);
                    }
                }
            }

            // Build the graph over the complete snapshot before it goes live.
            let rows_total = inner.by_id.len();
            if !inner.ids.is_empty() {
                let data: Vec<(&[f32], usize)> = (0..inner.ids.len())
                    .filter(|seg| inner.dims[*seg] > 0)
                    .map(|seg| (slice_of(&inner, seg as u32), seg))
                    .collect();
                let hnsw = Hnsw::new(
                    HNSW_M,
                    rows_total.max(1),
                    HNSW_EF_CONSTRUCTION,
                    HNSW_EF_SEARCH,
                    DistCosine {},
                );
                hnsw.parallel_insert_slice(&data);
                inner.hnsw = Some(hnsw);
            }

            let mut guard = self.inner.write().unwrap();
            *guard = inner;
            drop(guard);
            self.ready.store(true, Ordering::SeqCst);
            println!("[embedding-index] loaded rows={rows_total}");
            Ok(())
        })();

        // Re-open the phase for future reloads regardless of success; on failure
        // queries keep falling back to SQL and the next ensure_loaded retries.
        let mut phase = self.phase.lock().unwrap();
        phase.0 = LoadPhase::Idle;
        if let Err(e) = result {
            println!("[embedding-index] load failed: {e}");
        }
    }

    /// Snapshot for querying, or None while not loaded (kicks off the load).
    pub(crate) fn try_snapshot(&self) -> Option<IndexSnapshot<'_>> {
        if !self.ready.load(Ordering::SeqCst) {
            self.ensure_loaded();
            return None;
        }
        self.inner.read().ok().map(|inner| IndexSnapshot { inner })
    }

    /// Feed a freshly written embedding. While a load is in flight (or before
    /// the first one) the id is queued and folded into the snapshot before it
    /// goes live, so the index never misses a DB row.
    pub(crate) fn upsert(&self, file_id: i64, embedding: &[f32]) {
        if embedding.is_empty() {
            return;
        }
        let mut phase = self.phase.lock().unwrap();
        if phase.0 == LoadPhase::Loading || !self.ready.load(Ordering::SeqCst) {
            if !phase.1.contains(&file_id) {
                phase.1.push(file_id);
            }
            return;
        }
        drop(phase);

        let Ok(mut inner) = self.inner.write() else {
            return;
        };
        if let Some(&seg) = inner.by_id.get(&file_id) {
            let dim = inner.dims[seg as usize] as usize;
            if dim == embedding.len() {
                // The common case: same dimension, overwrite in place.
                let off = inner.offs[seg as usize] as usize;
                inner.arena[off..off + dim].copy_from_slice(embedding);
                return;
            }
            // Dimension changed (model swap): tombstone, then append below.
            inner.dims[seg as usize] = 0;
            inner.by_id.remove(&file_id);
        }
        let mut blob = Vec::with_capacity(embedding.len() * 4);
        for v in embedding {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        append_segment(&mut inner, file_id, &blob);
        if let Some(hnsw) = &inner.hnsw {
            let seg = inner.by_id[&file_id];
            hnsw.insert((slice_of(&inner, seg), seg as usize));
        }
    }

    /// Schedule a background reload when the live embedding count drifts far
    /// enough from the cached count (file deletions cannot be hooked).
    pub(crate) fn check_drift(&self, db_count: usize) {
        if !self.ready.load(Ordering::SeqCst) {
            return;
        }
        let phase = self.phase.lock().unwrap();
        if phase.0 == LoadPhase::Loading {
            return;
        }
        let Ok(inner) = self.inner.read() else {
            return;
        };
        let cached = inner.by_id.len();
        drop(inner);
        let drift = db_count.abs_diff(cached);
        let stale = drift > STALE_RELOAD_MIN && drift as f64 > cached as f64 * STALE_RELOAD_RATIO;
        drop(phase);
        if stale {
            self.ensure_loaded();
        }
    }
}

fn append_segment(inner: &mut IndexInner, id: i64, blob: &[u8]) {
    if let Some(&old_seg) = inner.by_id.get(&id) {
        // Loader fold-in can see an id twice (base + pending): tombstone the old.
        inner.dims[old_seg as usize] = 0;
    }
    let seg = inner.ids.len() as u32;
    inner.offs.push(inner.arena.len() as u64);
    inner.dims.push((blob.len() / 4) as u32);
    inner.ids.push(id);
    inner.by_id.insert(id, seg);
    inner
        .arena
        .extend(blob.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())));
}

fn slice_of<'a>(inner: &'a IndexInner, seg: u32) -> &'a [f32] {
    let dim = inner.dims[seg as usize] as usize;
    let off = inner.offs[seg as usize] as usize;
    &inner.arena[off..off + dim]
}

/// Exact 8-lane cosine over an in-memory slice. Mirrors
/// `t_sqlite::cosine_similarity_blob` (which decodes the blob first); the test
/// cross-checks the two so the index path can claim exactness.
pub(crate) fn cosine_similarity_slice(query: &[f32], query_norm: f32, values: &[f32]) -> f32 {
    if query_norm == 0.0 || values.len() != query.len() {
        return 0.0;
    }
    let mut dot_product = [0.0_f32; 8];
    let mut file_norm_squared = [0.0_f32; 8];
    let mut chunks = values.chunks_exact(8);
    let mut index = 0usize;
    for chunk in &mut chunks {
        for k in 0..8 {
            dot_product[k] += query[index + k] * chunk[k];
            file_norm_squared[k] += chunk[k] * chunk[k];
        }
        index += 8;
    }
    for (k, value) in chunks.remainder().iter().enumerate() {
        dot_product[0] += query[index + k] * value;
        file_norm_squared[0] += value * value;
    }
    let dot_product: f32 = std::iter::Sum::sum(dot_product.iter());
    let file_norm_squared: f32 = std::iter::Sum::sum(file_norm_squared.iter());
    let file_norm = file_norm_squared.sqrt();
    if file_norm == 0.0 {
        0.0
    } else {
        dot_product / (query_norm * file_norm)
    }
}

/// HNSW candidate preselection (phase B). Returns candidate slot ids to score
/// exactly. ef must scale with k — ef below k starves the search's internal
/// candidate list and the tail of results is lost (unit test caught exactly
/// this: ef=200/k=2048 dropped recall to 0.5 on random data).
pub(crate) fn knn_candidates(
    hnsw: &Hnsw<'static, f32, DistCosine>,
    query: &[f32],
    k: usize,
) -> Vec<usize> {
    let k = k.min(HNSW_QUERY_K);
    let ef = HNSW_EF_SEARCH.max(k);
    hnsw.search(query, k, ef).into_iter().map(|n| n.d_id).collect()
}

/// Exact scoring over the whole arena (no SQL filters) or the allowed id subset
/// (SQL pre-filtered). Parallel over segment ranges; order is irrelevant, the
/// caller sorts.
pub(crate) fn score_exact(
    snapshot: &IndexSnapshot,
    query: &[f32],
    query_norm: f32,
    threshold: f32,
    allowed: Option<&std::collections::HashSet<i64>>,
) -> Vec<(i64, f32)> {
    let total = snapshot.segment_count();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let chunk = total.div_ceil(workers.max(1));
    let mut scores = Vec::new();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let snapshot = &snapshot;
                let allowed = &allowed;
                scope.spawn(move || {
                    let lo = w * chunk;
                    let hi = total.min(lo + chunk);
                    let mut out = Vec::new();
                    for seg in lo..hi {
                        if let Some(set) = allowed {
                            if !set.contains(&snapshot.id_at(seg)) {
                                continue;
                            }
                        }
                        let vals = snapshot.segment_slice(seg as u32);
                        let score = cosine_similarity_slice(query, query_norm, vals);
                        if score > threshold {
                            out.push((snapshot.id_at(seg), score));
                        }
                    }
                    out
                })
            })
            .collect();
        for handle in handles {
            scores.extend(handle.join().unwrap());
        }
    });
    scores
}

/// Phase B: HNSW preselects candidates, exact kernel scores them. `allowed`
/// applies the SQL pre-filter to candidates; tombstoned segments score 0 and
/// fall out on their own.
pub(crate) fn score_ann(
    snapshot: &IndexSnapshot,
    query: &[f32],
    query_norm: f32,
    threshold: f32,
    allowed: Option<&std::collections::HashSet<i64>>,
) -> Vec<(i64, f32)> {
    let Some(hnsw) = snapshot.hnsw() else {
        return Vec::new();
    };
    knn_candidates(hnsw, query, HNSW_QUERY_K)
        .into_iter()
        .filter_map(|seg| {
            if let Some(set) = allowed {
                if !set.contains(&snapshot.id_at(seg)) {
                    return None;
                }
            }
            let score = cosine_similarity_slice(query, query_norm, snapshot.segment_slice(seg as u32));
            (score > threshold).then_some((snapshot.id_at(seg), score))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: u64) -> impl FnMut() -> f32 {
        let state = std::cell::Cell::new(seed | 1);
        move || {
            let mut x = state.get();
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            state.set(x);
            let v = x.wrapping_mul(0x2545F4914F6CDD1D);
            ((v >> 40) as f32) / ((1u64 << 24) as f32) * 4.0 - 2.0
        }
    }

    fn random_vector(seed: u64, dim: usize) -> Vec<f32> {
        let mut r = rng(seed);
        (0..dim).map(|_| r()).collect()
    }

    #[test]
    fn slice_kernel_matches_blob_semantics() {
        let a = random_vector(7, 512);
        let b = random_vector(9, 512);
        let norm = a.iter().map(|v| v * v).sum::<f32>().sqrt();
        let mut blob = Vec::new();
        for v in &b {
            blob.extend_from_slice(&v.to_le_bytes());
        }
        let via_slice = cosine_similarity_slice(&a, norm, &b);
        let via_blob = crate::t_sqlite::AFile::cosine_similarity_blob(&a, norm, &blob);
        assert!((via_slice - via_blob).abs() < 1e-5, "{via_slice} vs {via_blob}");
        // Dimension mismatch scores 0 in both kernels.
        let short = random_vector(11, 256);
        assert_eq!(cosine_similarity_slice(&a, norm, &short), 0.0);
        let mut short_blob = Vec::new();
        for v in &short {
            short_blob.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(
            crate::t_sqlite::AFile::cosine_similarity_blob(&a, norm, &short_blob),
            0.0
        );
    }

    #[test]
    fn upsert_overwrite_and_tombstone() {
        let index = EmbeddingIndex::new();
        // Not loaded: upsert queues as pending and must not panic.
        index.upsert(1, &[1.0, 2.0]);
        assert_eq!(index.phase.lock().unwrap().1, vec![1]);

        // Simulate a live loaded state.
        index.phase.lock().unwrap().0 = LoadPhase::Idle;
        index.ready.store(true, Ordering::SeqCst);
        index.upsert(1, &[1.0, 0.0]);
        index.upsert(2, &[0.0, 1.0]);
        {
            let inner = index.inner.read().unwrap();
            assert_eq!(inner.by_id.len(), 2);
            assert_eq!(slice_of(&inner, inner.by_id[&1]), &[1.0, 0.0]);
        }
        // Same id, different dimension: old segment tombstoned, new appended.
        index.upsert(1, &[0.5, 0.5, 0.5]);
        {
            let inner = index.inner.read().unwrap();
            assert_eq!(inner.by_id.len(), 2);
            assert_eq!(inner.dims[inner.by_id[&1] as usize] as usize, 3);
            assert_eq!(inner.dims.iter().filter(|&&d| d == 0).count(), 1);
        }
    }

    #[test]
    fn ann_recall_against_exact() {
        // 4k synthetic vectors, 20 queries: HNSW candidate set scored exactly must
        // cover (nearly) all items the exact full scan passes above threshold.
        let dim = 512usize;
        let n: usize = 4096;
        let corpus: Vec<Vec<f32>> = (0..n).map(|i| random_vector(1000u64 + i as u64, dim)).collect();
        let hns = Hnsw::<f32, DistCosine>::new(
            HNSW_M,
            n,
            HNSW_EF_CONSTRUCTION,
            HNSW_EF_SEARCH,
            DistCosine {},
        );
        let data: Vec<(&Vec<f32>, usize)> =
            corpus.iter().enumerate().map(|(i, v)| (v, i)).collect();
        hns.parallel_insert(&data);

        let mut recalls = Vec::new();
        for q in 0..20 {
            let query = random_vector(2000 + q, dim);
            let norm = query.iter().map(|v| v * v).sum::<f32>().sqrt();
            let threshold = 0.3f32;
            let exact_ids: Vec<usize> = corpus
                .iter()
                .enumerate()
                .filter(|(_, v)| cosine_similarity_slice(&query, norm, v) > threshold)
                .map(|(i, _)| i)
                .collect();
            if exact_ids.is_empty() {
                continue;
            }
            let ann_ids: Vec<usize> = knn_candidates(&hns, &query, HNSW_QUERY_K)
                .into_iter()
                .filter(|seg| cosine_similarity_slice(&query, norm, &corpus[*seg]) > threshold)
                .collect();
            let exact_set: std::collections::HashSet<_> = exact_ids.iter().copied().collect();
            let hit = ann_ids.iter().filter(|id| exact_set.contains(id)).count();
            recalls.push(hit as f64 / exact_ids.len() as f64);
        }
        let worst = recalls.iter().cloned().fold(1.0, f64::min);
        let mean = recalls.iter().sum::<f64>() / recalls.len().max(1) as f64;
        println!("ann recall mean={mean:.4} worst={worst:.4} queries={}", recalls.len());
        assert!(!recalls.is_empty(), "threshold produced no exact hits at all");
        assert!(worst >= 0.85, "ann recall floor breached: worst={worst:.4}");
    }
}
