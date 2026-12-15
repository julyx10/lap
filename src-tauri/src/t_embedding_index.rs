//! In-memory embedding index for semantic search (audit 3.1-A/B).
//!
//! A (default, exact): all embeddings cached in a flat f32 arena so queries never
//! re-read 2KB blobs from SQLite (arm E showed the blob transfer dominates: 578k
//! rows = 4.7s, almost all cache misses). Scoring stays the exact 8-lane cosine.
//!
//! B: HNSW candidate preselection is disabled until parallel graph construction
//! can be shown not to strand nodes. ANN requests fall back to exact scoring.
//!
//! Lifecycle: lazily loaded in a background thread on first search; `update_embedding`
//! feeds upserts (same-dim overwrite in place, dim change appends + tombstones);
//! single and batch file deletions update the snapshot; other deletion paths
//! invalidate it and searches use SQLite while the replacement is loading.
//!
//! Updates arriving during a load are applied to the live snapshot and queued
//! for the replacement. Publication and queue draining are atomic with upserts.
//! ANN is disabled: its cloned vectors and approximate candidates cannot meet
//! the exact threshold-search contract.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use hnsw_rs::prelude::{DistCosine, Hnsw};

#[cfg(test)]
const HNSW_M: usize = 16;
#[cfg(test)]
const HNSW_EF_CONSTRUCTION: usize = 16;
const HNSW_EF_SEARCH: usize = 200;
/// Experimental candidate limit. It cannot guarantee threshold completeness.
const HNSW_QUERY_K: usize = 2048;
/// Reload the whole index in the background when the live embedding count drifts
/// from the cached count by more than this (a supplementary drift check).
const STALE_RELOAD_MIN: usize = 64;
const STALE_RELOAD_RATIO: f64 = 0.01;
// Tombstoned segments otherwise retain their arena storage indefinitely.
const COMPACT_TOMBSTONE_MIN: usize = 4096;
/// Coalesce bursts of deletions before scanning the database again.
const INVALIDATION_QUIET_PERIOD: std::time::Duration = std::time::Duration::from_millis(100);

static INDEX: OnceLock<Arc<EmbeddingIndex>> = OnceLock::new();

pub(crate) fn global() -> &'static EmbeddingIndex {
    &INDEX.get_or_init(|| Arc::new(EmbeddingIndex::new()))
}

pub(crate) fn invalidate_global() {
    if let Some(index) = INDEX.get() { index.invalidate(); }
}

struct IndexInner {
    database_path: String,
    database_identity: Option<crate::t_sqlite::DatabaseIdentity>,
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

    pub(crate) fn matches_database(&self, path: &str) -> bool {
        self.inner.database_path == path
    }

    pub(crate) fn matches_database_identity(&self, path: &str, identity: Option<crate::t_sqlite::DatabaseIdentity>) -> bool {
        self.inner.database_path == path && self.inner.database_identity == identity
    }

    pub(crate) fn live_count(&self) -> usize {
        self.inner.by_id.len()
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
    generation: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    load_count: std::sync::atomic::AtomicUsize,
    phase: Mutex<(LoadPhase, HashMap<(String, Option<crate::t_sqlite::DatabaseIdentity>, i64), Option<Vec<f32>>>, Option<std::time::Instant>)>,
}

impl EmbeddingIndex {
    fn new() -> Self {
        Self {
            inner: RwLock::new(IndexInner {
                database_path: String::new(),
                database_identity: None,
                ids: Vec::new(),
                dims: Vec::new(),
                offs: Vec::new(),
                arena: Vec::new(),
                by_id: HashMap::new(),
                hnsw: None,
            }),
            ready: AtomicBool::new(false),
            generation: std::sync::atomic::AtomicU64::new(0),
            #[cfg(test)]
            load_count: std::sync::atomic::AtomicUsize::new(0),
            phase: Mutex::new((LoadPhase::Idle, HashMap::new(), None)),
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
            // Writes completed before this point are already in SQLite. Old
            // queues from a failed attempt need not be retained indefinitely.
            phase.1.clear();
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

    #[cfg(test)]
    pub(crate) fn test_load_count(&self) -> usize { self.load_count.load(Ordering::SeqCst) }

    #[cfg(test)]
    pub(crate) fn test_loading(&self) -> bool { self.phase.lock().unwrap().0 == LoadPhase::Loading }

    fn run_load(&self) {
        // Invalidation can continue while searches use SQLite. Start one scan
        // only after a quiet interval; capture its generation under the same
        // lock as invalidation so a later deletion still prevents publication.
        let generation = loop {
            let mut phase = self.phase.lock().unwrap();
            let remaining = phase.2.and_then(|at| INVALIDATION_QUIET_PERIOD.checked_sub(at.elapsed()));
            if let Some(remaining) = remaining {
                drop(phase);
                std::thread::sleep(remaining);
            } else {
                // Queued writes before this point have already committed and
                // will be in the upcoming SQLite snapshot. Replaying them can
                // otherwise resurrect rows deleted during the quiet period.
                phase.1.clear();
                break self.generation.load(Ordering::SeqCst);
            }
        };
        #[cfg(test)]
        self.load_count.fetch_add(1, Ordering::SeqCst);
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
                database_path: conn.database_path().to_owned(),
                database_identity: conn.database_identity(),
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

            // Publish under the same lock order as upsert. No update can fall
            // between draining the queue and replacing the live snapshot.
            if let Some(rows_total) = self.publish_loaded_at(inner, generation) {
                println!("[embedding-index] loaded rows={rows_total}");
            }
            Ok(())
        })();

        if let Err(e) = result {
            // Keep queued updates for the next attempt. During a reload, upsert
            // also updates the old live snapshot, so it stays usable on failure.
            let mut phase = self.phase.lock().unwrap();
            phase.0 = LoadPhase::Idle;
            println!("[embedding-index] load failed: {e}");
        }
    }

    #[cfg(test)]
    fn publish_loaded(&self, loaded: IndexInner) -> usize {
        self.publish_loaded_at(loaded, self.generation.load(Ordering::SeqCst)).unwrap()
    }

    fn publish_loaded_at(&self, mut loaded: IndexInner, generation: u64) -> Option<usize> {
        let mut live = self.inner.write().unwrap();
        let mut phase = self.phase.lock().unwrap();
        if self.generation.load(Ordering::SeqCst) != generation {
            phase.0 = LoadPhase::Idle;
            return None;
        }
        for ((path, identity, id), values) in phase.1.drain() {
            if path != loaded.database_path || identity != loaded.database_identity { continue; }
            if let Some(values) = values {
                upsert_inner(&mut loaded, id, &values);
            } else {
                remove_inner(&mut loaded, id);
            }
        }
        let rows_total = loaded.by_id.len();
        *live = loaded;
        self.ready.store(true, Ordering::SeqCst);
        phase.0 = LoadPhase::Idle;
        Some(rows_total)
    }

    /// Invalidate without waiting for existing readers. A loader started before
    /// this event is prevented from publishing its old database snapshot.
    pub(crate) fn invalidate(&self) {
        let mut phase = self.phase.lock().unwrap();
        phase.2 = Some(std::time::Instant::now());
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.ready.store(false, Ordering::SeqCst);
    }

    /// Snapshot for querying, or None while not loaded (kicks off the load).
    pub(crate) fn try_snapshot(&self) -> Option<IndexSnapshot<'_>> {
        if !self.ready.load(Ordering::SeqCst) {
            self.ensure_loaded();
            return None;
        }
        self.inner.read().ok().map(|inner| IndexSnapshot { inner })
    }

    /// Feed a freshly written embedding into the live and loading snapshots.
    #[cfg(test)]
    fn upsert(&self, file_id: i64, embedding: &[f32]) {
        self.upsert_for("", file_id, embedding);
    }

    #[cfg(test)]
    fn upsert_for(&self, path: &str, file_id: i64, embedding: &[f32]) {
        self.upsert_for_identity(path, None, file_id, embedding);
    }

    pub(crate) fn upsert_for_identity(&self, path: &str, identity: Option<crate::t_sqlite::DatabaseIdentity>, file_id: i64, embedding: &[f32]) {
        // Always acquire the live lock first: callers may hold a read snapshot
        // while checking drift, so phase -> live would create a lock inversion.
        let Ok(mut inner) = self.inner.write() else {
            return;
        };
        let mut phase = self.phase.lock().unwrap();
        if phase.0 == LoadPhase::Loading {
            phase.1.insert((path.to_owned(), identity, file_id), (!embedding.is_empty()).then(|| embedding.to_vec()));
        }
        if self.ready.load(Ordering::SeqCst) && inner.database_path == path && inner.database_identity == identity {
            if embedding.is_empty() {
                remove_inner(&mut inner, file_id);
            } else {
                upsert_inner(&mut inner, file_id, embedding);
            }
        }
    }

    /// Apply committed deletions without blocking an active search snapshot.
    /// On contention, invalidate instead so the writer never waits for a reader
    /// that may itself be executing a deletion hook.
    pub(crate) fn remove_for_identity(&self, path: &str, identity: Option<crate::t_sqlite::DatabaseIdentity>, ids: &[i64]) {
        if identity.is_none() { self.invalidate(); return; }
        let Ok(mut inner) = self.inner.try_write() else { self.invalidate(); return; };
        let mut phase = self.phase.lock().unwrap();
        if phase.0 == LoadPhase::Loading {
            for &id in ids { phase.1.insert((path.to_owned(), identity, id), None); }
        }
        if self.ready.load(Ordering::SeqCst) && inner.database_path == path && inner.database_identity == identity {
            for &id in ids { remove_inner(&mut inner, id); }
            let tombstones = inner.ids.len().saturating_sub(inner.by_id.len());
            if tombstones >= COMPACT_TOMBSTONE_MIN && tombstones >= inner.ids.len().div_ceil(4) {
                // Rebuild lazily on the next search; retain the same generation
                // protection used for broad deletions while the SQL path serves reads.
                phase.2 = Some(std::time::Instant::now());
                self.generation.fetch_add(1, Ordering::SeqCst);
                self.ready.store(false, Ordering::SeqCst);
            }
        }
    }

    /// Schedule a background reload when the live embedding count drifts far
    /// enough from the cached count.
    pub(crate) fn check_drift(&self, db_count: usize, cached: usize) {
        if !self.ready.load(Ordering::SeqCst) {
            return;
        }
        let drift = db_count.abs_diff(cached);
        let stale = drift > STALE_RELOAD_MIN && drift as f64 > cached as f64 * STALE_RELOAD_RATIO;
        if stale {
            self.ensure_loaded();
        }
    }
}

fn remove_inner(inner: &mut IndexInner, file_id: i64) {
    inner.hnsw = None;
    if let Some(seg) = inner.by_id.remove(&file_id) {
        inner.dims[seg as usize] = 0;
    }
}

fn upsert_inner(inner: &mut IndexInner, file_id: i64, embedding: &[f32]) {
    // Any modification invalidates a future graph: it holds cloned vectors.
    inner.hnsw = None;
    if let Some(&seg) = inner.by_id.get(&file_id) {
        let dim = inner.dims[seg as usize] as usize;
        if dim == embedding.len() {
            let off = inner.offs[seg as usize] as usize;
            inner.arena[off..off + dim].copy_from_slice(embedding);
            return;
        }
    }
    let mut blob = Vec::with_capacity(embedding.len() * 4);
    for v in embedding {
        blob.extend_from_slice(&v.to_le_bytes());
    }
    append_segment(inner, file_id, &blob);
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

/// Exact scoring over the whole arena or an SQL-prefiltered subset.
pub(crate) fn score_exact(
    snapshot: &IndexSnapshot,
    query: &[f32],
    query_norm: f32,
    threshold: f32,
    allowed: Option<&std::collections::HashSet<i64>>,
) -> Vec<(i64, f32)> {
    // Random lookups avoid scanning the arena for small scopes. Keep the
    // threshold conservative: larger scopes benefit from parallel sequential
    // traversal. Negative thresholds need the original tombstone semantics.
    if let Some(ids) = allowed {
        if threshold >= 0.0 && ids.len() <= 4096 && ids.len().saturating_mul(100) <= snapshot.segment_count() {
            return score_exact_by_id(snapshot, query, query_norm, threshold, ids);
        }
    }
    score_exact_scan(snapshot, query, query_norm, threshold, allowed)
}

fn score_exact_by_id(
    snapshot: &IndexSnapshot,
    query: &[f32],
    query_norm: f32,
    threshold: f32,
    allowed: &std::collections::HashSet<i64>,
) -> Vec<(i64, f32)> {
    allowed.iter().filter_map(|id| {
        let &seg = snapshot.inner.by_id.get(id)?;
        let score = cosine_similarity_slice(query, query_norm, snapshot.segment_slice(seg));
        (score > threshold).then_some((*id, score))
    }).collect()
}

fn score_exact_scan(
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

/// Threshold searches require every match. Approximate candidates cannot prove
/// completeness, even when their count is below the candidate limit, so an ANN
/// request is scored exactly until an explicit approximate contract exists.
pub(crate) fn score_ann(
    snapshot: &IndexSnapshot,
    query: &[f32],
    query_norm: f32,
    threshold: f32,
    allowed: Option<&std::collections::HashSet<i64>>,
) -> Vec<(i64, f32)> {
    score_exact(snapshot, query, query_norm, threshold, allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_lookup_matches_scan_with_tombstones_and_edge_cases() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        for id in 0..1000 {
            index.upsert(id, &[1.0, (id % 5) as f32]);
        }
        index.upsert(1, &[1.0, 0.0, 0.0]); // old slot is a tombstone
        index.upsert(2, &[0.0, 0.0]);
        index.upsert(3, &[1.0, 0.0]);
        index.upsert(4, &[1.0, 0.0]); // identical scores
        { let mut inner = index.inner.write().unwrap(); remove_inner(&mut inner, 5); }
        let snapshot = index.try_snapshot().unwrap();
        for ids in [vec![], vec![1, 2, 3, 4, 5, 3, 9999], (0..1000).collect()] {
            let allowed: std::collections::HashSet<_> = ids.into_iter().collect();
            for (query, norm, threshold) in [(&[1.0, 0.0][..], 1.0, 0.0), (&[1.0, 0.0][..], 1.0, 0.5), (&[0.0, 0.0][..], 0.0, 0.0), (&[1.0, 0.0, 0.0][..], 1.0, 0.0)] {
                let normalize = |mut scores: Vec<(i64, f32)>| {
                    scores.sort_unstable_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then_with(|| a.0.cmp(&b.0)));
                    scores.into_iter().map(|(id, score)| (id, score.to_bits())).collect::<Vec<_>>()
                };
                assert_eq!(normalize(score_exact_by_id(&snapshot, query, norm, threshold, &allowed)), normalize(score_exact_scan(&snapshot, query, norm, threshold, Some(&allowed))));
                assert_eq!(normalize(score_exact(&snapshot, query, norm, threshold, Some(&allowed))), normalize(score_exact_scan(&snapshot, query, norm, threshold, Some(&allowed))));
            }
        }
    }

    #[test]
    #[ignore = "release-only synthetic scoring profile"]
    fn subset_lookup_scoring_profile() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        let mut vector = vec![0.0; 128]; vector[0] = 1.0;
        for id in 0..100_000 { index.upsert(id, &vector); }
        let snapshot = index.try_snapshot().unwrap();
        for size in [100, 1000, 4096, 10000, 50000] {
            let ids: std::collections::HashSet<i64> = (0..size).map(|i| i * 100_000 / size).collect();
            for (label, query) in [("hit", 0), ("miss", 1)] {
                let mut q = vec![0.0; 128]; q[query] = 1.0;
                let measure = |lookup: bool| {
                    let start = std::time::Instant::now();
                    for _ in 0..10 {
                        std::hint::black_box(if lookup { score_exact_by_id(&snapshot, &q, 1.0, 0.5, &ids) } else { score_exact_scan(&snapshot, &q, 1.0, 0.5, Some(&ids)) });
                    }
                    start.elapsed().as_secs_f64() * 100.0
                };
                println!("SUBSET size={size} case={label} lookup_ms={:.3} scan_ms={:.3}", measure(true), measure(false));
            }
        }
    }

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
        // Before loading, SQLite is authoritative; don't retain all vectors.
        index.upsert(1, &[1.0, 2.0]);
        assert!(index.phase.lock().unwrap().1.is_empty());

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
    fn updates_during_reload_survive_publication_and_remain_live() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        index.upsert(1, &[1.0, 0.0]);
        let mut loading = IndexInner {
            database_path: String::new(), database_identity: None, ids: Vec::new(), dims: Vec::new(), offs: Vec::new(),
            arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut loading, 1, &[1.0, 0.0]);
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        index.upsert(1, &[0.0, 1.0]);
        index.upsert(2, &[0.0, 1.0]);
        {
            let snapshot = index.try_snapshot().unwrap();
            assert_eq!(score_exact(&snapshot, &[0.0, 1.0], 1.0, 0.5, None).len(), 2);
        }
        index.publish_loaded(loading);
        let snapshot = index.try_snapshot().unwrap();
        let mut found = score_exact(&snapshot, &[0.0, 1.0], 1.0, 0.5, None);
        found.sort_by_key(|v| v.0);
        assert_eq!(found, vec![(1, 1.0), (2, 1.0)]);
        assert!(index.phase.lock().unwrap().1.is_empty());
    }

    #[test]
    fn loading_respects_database_identity_and_empty_update() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        index.inner.write().unwrap().database_path = "library-a".into();
        index.upsert_for("library-a", 1, &[1.0, 0.0]);
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        index.upsert_for("library-b", 1, &[0.0, 1.0]);
        index.upsert_for("library-a", 1, &[]);
        let mut loading = IndexInner {
            database_path: "library-b".into(), database_identity: None, ids: Vec::new(), dims: Vec::new(),
            offs: Vec::new(), arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut loading, 1, &[1.0, 0.0]);
        index.publish_loaded(loading);
        let snapshot = index.try_snapshot().unwrap();
        assert!(snapshot.matches_database("library-b"));
        assert!(!snapshot.matches_database("library-a"));
        assert_eq!(score_exact(&snapshot, &[0.0, 1.0], 1.0, 0.5, None), vec![(1, 1.0)]);
    }

    #[test]
    fn delete_and_update_queued_during_load_follow_order_and_identity() {
        let identity = Some(crate::t_sqlite::test_database_identity(1));
        let other_identity = Some(crate::t_sqlite::test_database_identity(2));
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        {
            let mut inner = index.inner.write().unwrap();
            inner.database_path = "library-a".into();
            inner.database_identity = identity;
        }
        index.upsert_for_identity("library-a", identity, 1, &[1.0,0.0]);
        index.upsert_for_identity("library-a", identity, 2, &[1.0,0.0]);
        let mut loading = IndexInner {
            database_path: "library-a".into(), database_identity: identity, ids: Vec::new(), dims: Vec::new(),
            offs: Vec::new(), arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut loading, 1, &[1.0,0.0]);
        upsert_inner(&mut loading, 2, &[1.0,0.0]);
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        index.upsert_for_identity("library-a", identity, 1, &[0.0,1.0]);
        index.remove_for_identity("library-a", identity, &[1,2]);
        index.upsert_for_identity("library-a", identity, 2, &[0.0,1.0]);
        index.remove_for_identity("library-a", other_identity, &[2]);
        index.publish_loaded(loading);
        let snapshot = index.try_snapshot().unwrap();
        assert_eq!(snapshot.live_count(), 1);
        assert_eq!(score_exact(&snapshot, &[0.0,1.0], 1.0, 0.5, None), vec![(2,1.0)]);
    }

    #[test]
    fn contended_delete_invalidates_instead_of_blocking_a_reader() {
        let identity = Some(crate::t_sqlite::test_database_identity(1));
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        let snapshot = index.try_snapshot().unwrap();
        index.remove_for_identity("library-a", identity, &[1]);
        assert!(!index.ready.load(Ordering::SeqCst));
        drop(snapshot);
    }

    #[test]
    fn many_deleted_segments_trigger_compaction() {
        let identity = Some(crate::t_sqlite::test_database_identity(1));
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        {
            let mut inner = index.inner.write().unwrap();
            inner.database_path = "library-a".into();
            inner.database_identity = identity;
            for id in 0..5000 { upsert_inner(&mut inner, id, &[1.0,0.0]); }
        }
        let ids: Vec<_> = (0..4096).collect();
        let generation = index.generation.load(Ordering::SeqCst);
        index.remove_for_identity("library-a", identity, &ids);
        assert!(!index.ready.load(Ordering::SeqCst));
        assert!(index.generation.load(Ordering::SeqCst) > generation);
        assert_eq!(index.inner.read().unwrap().by_id.len(), 904);
    }

    #[test]
    fn invalidation_prevents_an_old_loader_from_publishing() {
        let index = EmbeddingIndex::new();
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        let generation = index.generation.load(Ordering::SeqCst);
        let mut stale = IndexInner {
            database_path: String::new(), database_identity: None, ids: Vec::new(),
            dims: Vec::new(), offs: Vec::new(), arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut stale, 1, &[1.0, 0.0]);
        index.invalidate();
        assert!(index.publish_loaded_at(stale, generation).is_none());
        assert!(!index.ready.load(Ordering::SeqCst));
        assert!(index.inner.read().unwrap().by_id.is_empty());
    }

    #[test]
    fn deleted_row_during_load_is_excluded_and_reused_id_gets_new_vector() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        let mut loading = IndexInner {
            database_path: String::new(), database_identity: None, ids: Vec::new(), dims: Vec::new(),
            offs: Vec::new(), arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut loading, 1, &[1.0, 0.0]);
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        index.publish_loaded(loading);
        let no_live_db_rows = std::collections::HashSet::new();
        let snapshot = index.try_snapshot().unwrap();
        assert!(score_exact(&snapshot, &[1.0, 0.0], 1.0, 0.5, Some(&no_live_db_rows)).is_empty());
        drop(snapshot);
        // A replacement ID receives its committed embedding through the write hook.
        index.upsert(1, &[0.0, 1.0]);
        let snapshot = index.try_snapshot().unwrap();
        assert_eq!(score_exact(&snapshot, &[0.0, 1.0], 1.0, 0.5, None), vec![(1, 1.0)]);
    }

    #[test]
    fn clearing_embedding_during_load_removes_stale_segment() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        index.upsert(1, &[1.0, 0.0]);
        let mut loading = IndexInner {
            database_path: String::new(), database_identity: None, ids: Vec::new(), dims: Vec::new(),
            offs: Vec::new(), arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
        };
        upsert_inner(&mut loading, 1, &[1.0, 0.0]);
        index.phase.lock().unwrap().0 = LoadPhase::Loading;
        index.upsert(1, &[]);
        index.publish_loaded(loading);
        let snapshot = index.try_snapshot().unwrap();
        assert_eq!(snapshot.live_count(), 0);
        assert!(score_exact(&snapshot, &[1.0, 0.0], 1.0, 0.5, None).is_empty());
    }

    #[test]
    fn concurrent_upsert_and_publication_preserve_updates() {
        for _ in 0..100 {
            let index = EmbeddingIndex::new();
            index.ready.store(true, Ordering::SeqCst);
            index.phase.lock().unwrap().0 = LoadPhase::Loading;
            let loading = IndexInner {
                database_path: String::new(), database_identity: None, ids: Vec::new(), dims: Vec::new(), offs: Vec::new(),
                arena: Vec::new(), by_id: HashMap::new(), hnsw: None,
            };
            std::thread::scope(|scope| {
                scope.spawn(|| index.upsert(7, &[0.0, 1.0]));
                scope.spawn(|| { index.publish_loaded(loading); });
            });
            let snapshot = index.try_snapshot().unwrap();
            assert_eq!(score_exact(&snapshot, &[0.0, 1.0], 1.0, 0.5, None), vec![(7, 1.0)]);
        }
    }

    #[test]
    fn exact_fallback_returns_more_than_candidate_limit() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        for id in 0..(HNSW_QUERY_K + 100) {
            index.upsert(id as i64, &[1.0, id as f32 / 100_000.0]);
        }
        // Even an available but incomplete graph cannot truncate results.
        index.inner.write().unwrap().hnsw = Some(Hnsw::new(
            HNSW_M, 1, HNSW_EF_CONSTRUCTION, HNSW_EF_SEARCH, DistCosine {},
        ));
        let snapshot = index.try_snapshot().unwrap();
        let scores = score_ann(&snapshot, &[1.0, 0.0], 1.0, 0.9, None);
        assert_eq!(scores.len(), HNSW_QUERY_K + 100);
    }

    #[test]
    fn graph_is_invalidated_on_same_dimension_update() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        index.upsert(1, &[1.0, 0.0]);
        index.inner.write().unwrap().hnsw = Some(Hnsw::new(
            HNSW_M, 1, HNSW_EF_CONSTRUCTION, HNSW_EF_SEARCH, DistCosine {},
        ));
        index.upsert(1, &[0.0, 1.0]);
        let snapshot = index.try_snapshot().unwrap();
        assert!(snapshot.hnsw().is_none());
        assert_eq!(score_ann(&snapshot, &[0.0, 1.0], 1.0, 0.5, None), vec![(1, 1.0)]);
    }

    #[test]
    fn ann_without_graph_falls_back_to_exact_and_respects_filter() {
        let index = EmbeddingIndex::new();
        index.ready.store(true, Ordering::SeqCst);
        index.upsert(1, &[1.0, 0.0]);
        index.upsert(2, &[1.0, 0.0]);
        index.upsert(3, &[0.0, 1.0]);
        let snapshot = index.try_snapshot().unwrap();
        assert!(snapshot.hnsw().is_none());
        let allowed = [2, 3].into_iter().collect();
        assert_eq!(score_ann(&snapshot, &[1.0, 0.0], 1.0, 0.5, Some(&allowed)), vec![(2, 1.0)]);
    }

    #[test]
    #[ignore = "known HNSW limitation: identical vectors can still be unreachable"]
    fn ann_full_width_reaches_many_identical_vectors() {
        let n = 1024;
        let vector = vec![1.0_f32; 32];
        let data: Vec<_> = (0..n).map(|id| (&vector, id)).collect();
        let hns = Hnsw::<f32, DistCosine>::new(
            HNSW_M, n, HNSW_EF_CONSTRUCTION, HNSW_EF_SEARCH, DistCosine {},
        );
        hns.parallel_insert(&data);
        let reachable: std::collections::HashSet<_> = hns
            .search(&vector, n, n)
            .into_iter()
            .map(|neighbor| neighbor.d_id)
            .collect();
        assert_eq!(reachable.len(), n, "identical vectors became unreachable");
    }

    #[test]
    #[ignore = "parallel graph can still contain unreachable nodes; production uses exact search"]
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

        // Before testing approximate recall, make sure a full-width search can
        // actually reach every point inserted by the parallel builder.
        let reachable: std::collections::HashSet<_> = hns
            .search(&corpus[1000], n, n)
            .into_iter()
            .map(|neighbor| neighbor.d_id)
            .collect();
        assert_eq!(reachable.len(), n, "parallel graph contains unreachable nodes");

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
