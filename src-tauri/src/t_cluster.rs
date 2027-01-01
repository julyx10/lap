use crate::t_common;
use crate::t_sqlite;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};

/// Clustering progress information
#[derive(Clone, serde::Serialize)]
pub struct ClusterProgress {
    pub phase: String, // "incremental_assign", "graph", "iterate", "converged", "assign", "thumbnail"
    pub current: usize,
    pub total: usize,
}

/// A normalized embedding in the unassigned pool.
#[derive(Clone)]
struct PoolFace {
    face_id: i64,
    file_id: i64,
    embedding: Vec<f32>,
}

#[derive(Clone)]
struct PersonState {
    id: i64,
    centroid: Option<Vec<f32>>,
    count: i64,
}

#[derive(Clone, Copy)]
struct PendingAssignment {
    face_id: i64,
    person_index: usize,
}

#[derive(Clone, Copy)]
struct Edge {
    to: u32,
    weight: f32,
}

#[derive(Default)]
struct StageBOutcome {
    created: usize,
    new_person_ids: Vec<i64>,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Calculate cosine distance between two PRE-PARSED normalized embeddings.
fn cosine_distance(emb1: &[f32], emb2: &[f32]) -> f32 {
    let similarity: f32 = emb1.iter().zip(emb2.iter()).map(|(x, y)| x * y).sum();
    1.0 - similarity.clamp(-1.0, 1.0)
}

fn normalize(vector: &mut [f32]) -> bool {
    let norm: f32 = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= f32::EPSILON {
        return false;
    }
    for value in vector.iter_mut() {
        *value /= norm;
    }
    true
}

/// Parse raw little-endian f32 bytes into a normalized vector.
fn parse_embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut values: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if !normalize(&mut values) {
        return None;
    }
    Some(values)
}

fn embedding_to_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn load_persons(conn: &Connection) -> Result<Vec<PersonState>, String> {
    let mut stmt = conn
        .prepare("SELECT id, centroid, centroid_count FROM persons ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let id: i64 = row.get(0)?;
            let centroid: Option<Vec<u8>> = row.get(1)?;
            let count: i64 = row.get(2)?;
            Ok((id, centroid, count))
        })
        .map_err(|e| e.to_string())?;

    let mut persons = Vec::new();
    for row in rows {
        let (id, centroid_bytes, count) = row.map_err(|e| e.to_string())?;
        persons.push(PersonState {
            id,
            centroid: centroid_bytes.as_deref().and_then(parse_embedding),
            count,
        });
    }
    Ok(persons)
}

fn load_unassigned_faces(conn: &Connection) -> Result<Vec<PoolFace>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, file_id, embedding FROM faces
             WHERE person_id IS NULL AND is_ignored = 0 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let face_id: i64 = row.get(0)?;
            let file_id: i64 = row.get(1)?;
            let embedding: Option<Vec<u8>> = row.get(2)?;
            Ok((face_id, file_id, embedding))
        })
        .map_err(|e| e.to_string())?;

    let mut faces = Vec::new();
    for row in rows {
        let (face_id, file_id, embedding) = row.map_err(|e| e.to_string())?;
        if let Some(embedding) = embedding.as_deref().and_then(parse_embedding) {
            faces.push(PoolFace {
                face_id,
                file_id,
                embedding,
            });
        }
    }
    Ok(faces)
}

fn load_rejections(conn: &Connection) -> Result<HashMap<i64, HashSet<i64>>, String> {
    let mut stmt = conn
        .prepare("SELECT face_id, person_id FROM face_rejections")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?;

    let mut rejections: HashMap<i64, HashSet<i64>> = HashMap::new();
    for row in rows {
        let (face_id, person_id) = row.map_err(|e| e.to_string())?;
        rejections.entry(face_id).or_default().insert(person_id);
    }
    Ok(rejections)
}

/// Existing (person, file) pairs needed by Stage A's same-photo guard.
fn load_file_conflicts(conn: &Connection) -> Result<HashSet<(i64, i64)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT f.person_id, f.file_id FROM faces f
             WHERE f.person_id IS NOT NULL AND f.is_ignored = 0
               AND f.file_id IN (
                   SELECT file_id FROM faces
                   WHERE person_id IS NULL AND is_ignored = 0
               )",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut conflicts = HashSet::new();
    for row in rows {
        conflicts.insert(row.map_err(|e| e.to_string())?);
    }
    Ok(conflicts)
}

fn centroid_from_faces(
    conn: &Connection,
    person_id: i64,
) -> Result<(Option<Vec<f32>>, i64), String> {
    let mut stmt = conn
        .prepare(
            "SELECT embedding FROM faces
             WHERE person_id = ?1 AND is_ignored = 0 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([person_id], |row| row.get::<_, Option<Vec<u8>>>(0))
        .map_err(|e| e.to_string())?;

    let mut sum: Option<Vec<f32>> = None;
    let mut count = 0i64;
    for row in rows {
        let bytes = row.map_err(|e| e.to_string())?;
        let Some(embedding) = bytes.as_deref().and_then(parse_embedding) else {
            continue;
        };
        match sum.as_mut() {
            Some(acc) if acc.len() == embedding.len() => {
                for (a, b) in acc.iter_mut().zip(embedding.iter()) {
                    *a += *b;
                }
            }
            Some(_) => continue,
            None => sum = Some(embedding.clone()),
        }
        count += 1;
    }

    let centroid = match sum {
        Some(mut acc) => {
            if normalize(&mut acc) {
                Some(acc)
            } else {
                None
            }
        }
        None => None,
    };
    Ok((centroid, count))
}

/// Legacy people did not have stored centroids. Compute them once, lazily,
/// immediately before the first incremental clustering run. Cancellation
/// leaves any already committed chunks intact; the rest is retried next run.
fn backfill_missing_centroids<C>(
    conn: &Connection,
    is_cancelled: &C,
) -> Result<bool, String>
where
    C: Fn() -> bool,
{
    let person_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT id FROM persons
                 WHERE centroid IS NULL OR centroid_count = 0 ORDER BY id",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    if person_ids.is_empty() {
        return Ok(true);
    }

    let mut updates = Vec::new();
    for person_id in person_ids {
        if is_cancelled() {
            return Ok(false);
        }
        let (centroid, count) = centroid_from_faces(conn, person_id)?;
        if let Some(centroid) = centroid {
            updates.push((person_id, centroid, count));
        }
    }

    let now = now_seconds();
    for chunk in updates.chunks(t_common::CLUSTER_BATCH_COMMIT_SIZE) {
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for (person_id, centroid, count) in chunk {
            tx.execute(
                "UPDATE persons SET centroid = ?1, centroid_count = ?2, updated_at = ?3
                 WHERE id = ?4",
                params![embedding_to_bytes(centroid), count, now, person_id],
            )
            .map_err(|e| e.to_string())?;
        }
        if is_cancelled() {
            return Ok(false);
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(true)
}

fn update_centroid_online(person: &mut PersonState, embedding: &[f32]) {
    match person.centroid.as_mut() {
        Some(centroid) if centroid.len() == embedding.len() => {
            let count = person.count.max(0) as f32;
            for (value, added) in centroid.iter_mut().zip(embedding.iter()) {
                *value = *value * count + *added;
            }
            if normalize(centroid) {
                person.count = person.count.max(0) + 1;
            }
        }
        _ => {
            let mut centroid = embedding.to_vec();
            if normalize(&mut centroid) {
                person.centroid = Some(centroid);
                person.count = 1;
            }
        }
    }
}

/// Apply a Stage A batch. Returning `false` means cancellation was observed
/// immediately before commit, so the transaction was rolled back unchanged.
fn flush_stage_a<C>(
    conn: &Connection,
    pending: &[PendingAssignment],
    persons: &mut [PersonState],
    is_cancelled: &C,
) -> Result<bool, String>
where
    C: Fn() -> bool,
{
    if pending.is_empty() {
        return Ok(true);
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut touched = Vec::new();
    let mut failed: HashSet<usize> = HashSet::new();
    for assignment in pending {
        let person_id = persons[assignment.person_index].id;
        let changed = tx
            .execute(
                "UPDATE faces SET person_id = ?1
                 WHERE id = ?2 AND person_id IS NULL
                   AND assignment_source = 0 AND is_ignored = 0",
                params![person_id, assignment.face_id],
            )
            .map_err(|e| e.to_string())?;
        touched.push(assignment.person_index);
        if changed == 0 {
            failed.insert(assignment.person_index);
        }
    }
    touched.sort_unstable();
    touched.dedup();

    if is_cancelled() {
        // Dropping the transaction rolls back every update in this batch.
        return Ok(false);
    }

    let now = now_seconds();
    for &index in &touched {
        if failed.contains(&index) {
            let (centroid, count) = centroid_from_faces(&tx, persons[index].id)?;
            persons[index].centroid = centroid;
            persons[index].count = count;
        }
        let (bytes, count) = match persons[index].centroid.as_deref() {
            Some(centroid) => (Some(embedding_to_bytes(centroid)), persons[index].count),
            None => (None, 0),
        };
        tx.execute(
            "UPDATE persons SET centroid = ?1, centroid_count = ?2, updated_at = ?3
             WHERE id = ?4",
            params![bytes, count, now, persons[index].id],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

fn insert_top_k(candidates: &mut Vec<Edge>, edge: Edge, max_edges: usize) {
    if candidates.len() >= max_edges {
        if let Some(last) = candidates.last() {
            // The list is sorted descending: a weaker edge can neither enter
            // nor improve an existing duplicate.
            if edge.weight <= last.weight {
                return;
            }
        }
    }
    if let Some(existing) = candidates.iter_mut().find(|item| item.to == edge.to) {
        if edge.weight > existing.weight {
            existing.weight = edge.weight;
            candidates.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        }
        return;
    }
    if candidates.len() < max_edges {
        candidates.push(edge);
        candidates.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    } else if let Some(last) = candidates.last() {
        if edge.weight > last.weight {
            candidates.pop();
            candidates.push(edge);
            candidates.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        }
    }
}

fn random_unit_vector<R: Rng>(dimension: usize, rng: &mut R) -> Vec<f32> {
    // Box-Muller gives an isotropic Gaussian direction, so the resulting
    // hyperplane is a random unit normal.
    let mut vector = Vec::with_capacity(dimension);
    for _ in 0..dimension {
        let u1 = rng.r#gen::<f32>().max(f32::MIN_POSITIVE);
        let u2 = rng.r#gen::<f32>();
        let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos();
        vector.push(z);
    }
    normalize(&mut vector);
    vector
}

fn lsh_hash(embedding: &[f32], planes: &[Vec<f32>]) -> u32 {
    let mut hash = 0u32;
    for (bit, plane) in planes.iter().enumerate() {
        let dot: f32 = embedding.iter().zip(plane.iter()).map(|(a, b)| a * b).sum();
        if dot > 0.0 {
            hash |= 1u32 << bit;
        }
    }
    hash
}

fn cluster_worker_count(item_count: usize) -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(item_count.max(1))
}

fn build_exact_graph<F, C>(
    faces: &[PoolFace],
    threshold: f32,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<Option<Vec<Vec<Edge>>>, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    const K_NEIGHBORS: usize = t_common::K_NEIGHBORS;
    let n = faces.len();
    let mut candidates: Vec<Vec<Edge>> = vec![Vec::new(); n];
    if n <= 1 {
        return Ok(Some(candidates));
    }

    let workers = cluster_worker_count(n);
    if workers <= 1 || n < 64 {
        let total_pairs = n.saturating_mul(n.saturating_sub(1)) / 2;
        let mut pairs_done: usize = 0;
        let mut last_pct: usize = 0;

        for i in 0..n {
            if is_cancelled() {
                return Ok(None);
            }
            for j in (i + 1)..n {
                if faces[i].file_id != faces[j].file_id {
                    let distance = cosine_distance(&faces[i].embedding, &faces[j].embedding);
                    if distance < threshold {
                        let weight = (1.0 - distance) * (1.0 - distance);
                        insert_top_k(&mut candidates[i], Edge { to: j as u32, weight }, K_NEIGHBORS);
                        insert_top_k(&mut candidates[j], Edge { to: i as u32, weight }, K_NEIGHBORS);
                    }
                }
                pairs_done += 1;
            }

            let pct = if total_pairs > 0 {
                pairs_done * 100 / total_pairs
            } else {
                100
            };
            if pct >= last_pct + 5 || (i + 1 == n && pct != last_pct) {
                progress(ClusterProgress {
                    phase: "graph".to_string(),
                    current: pct,
                    total: 100,
                });
                last_pct = pct;
            }
        }
        return Ok(Some(candidates));
    }

    // Parallel exact kNN: process disjoint row blocks so workers never contend on locks.
    let block_size = (n / (workers * 4)).clamp(32, 256);
    let mut last_pct = 0usize;
    for block_start in (0..n).step_by(block_size * workers) {
        if is_cancelled() {
            return Ok(None);
        }
        let block_end = (block_start + block_size * workers).min(n);
        let sub_slice = &mut candidates[block_start..block_end];
        let sub_len = sub_slice.len();
        let step = sub_len.div_ceil(workers);
        std::thread::scope(|s| {
            for (chunk_idx, out_chunk) in sub_slice.chunks_mut(step).enumerate() {
                let row_base = block_start + chunk_idx * step;
                s.spawn(move || {
                    for (offset, row_edges) in out_chunk.iter_mut().enumerate() {
                        let i = row_base + offset;
                        let fi = &faces[i];
                        for (j, fj) in faces.iter().enumerate() {
                            if j == i || fi.file_id == fj.file_id {
                                continue;
                            }
                            let distance = cosine_distance(&fi.embedding, &fj.embedding);
                            if distance < threshold {
                                let weight = (1.0 - distance) * (1.0 - distance);
                                insert_top_k(row_edges, Edge { to: j as u32, weight }, K_NEIGHBORS);
                            }
                        }
                    }
                });
            }
        });
        let pct = block_end * 100 / n;
        if pct >= last_pct + 5 || block_end == n {
            progress(ClusterProgress {
                phase: "graph".to_string(),
                current: pct,
                total: 100,
            });
            last_pct = pct;
        }
    }
    Ok(Some(candidates))
}

fn build_lsh_graph<F, C>(
    faces: &[PoolFace],
    threshold: f32,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<Option<Vec<Vec<Edge>>>, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    const K_NEIGHBORS: usize = t_common::K_NEIGHBORS;
    let n = faces.len();
    let dimension = faces.first().map(|face| face.embedding.len()).unwrap_or(0);
    let mut candidates: Vec<Vec<Edge>> = vec![Vec::new(); n];
    let mut rng = StdRng::seed_from_u64(t_common::LSH_SEED);
    let workers = cluster_worker_count(n);

    for table in 0..t_common::LSH_NUM_TABLES {
        if is_cancelled() {
            return Ok(None);
        }
        let planes: Vec<Vec<f32>> = (0..t_common::LSH_NUM_BITS)
            .map(|_| random_unit_vector(dimension, &mut rng))
            .collect();

        // Parallelize LSH hyperplane projections across cores.
        let mut hashes = vec![0u32; n];
        if workers <= 1 || n < 512 {
            for (index, face) in faces.iter().enumerate() {
                hashes[index] = lsh_hash(&face.embedding, &planes);
            }
        } else {
            let step = n.div_ceil(workers);
            std::thread::scope(|s| {
                for (face_chunk, hash_chunk) in faces.chunks(step).zip(hashes.chunks_mut(step)) {
                    let planes_ref = &planes;
                    s.spawn(move || {
                        for (face, out) in face_chunk.iter().zip(hash_chunk.iter_mut()) {
                            *out = lsh_hash(&face.embedding, planes_ref);
                        }
                    });
                }
            });
        }

        let mut buckets: HashMap<u32, Vec<u32>> = HashMap::with_capacity(n);
        for (index, &hash) in hashes.iter().enumerate() {
            buckets.entry(hash).or_default().push(index as u32);
        }

        // Parallelize per-node bucket candidate scoring over disjoint slices of `candidates`.
        if workers <= 1 || n < 512 {
            for i in 0..n {
                if i % 4096 == 0 && is_cancelled() {
                    return Ok(None);
                }
                let Some(bucket) = buckets.get(&hashes[i]) else {
                    continue;
                };
                for &candidate in bucket.iter().take(t_common::LSH_MAX_BUCKET_SCAN) {
                    let j = candidate as usize;
                    if j == i || faces[i].file_id == faces[j].file_id {
                        continue;
                    }
                    let distance = cosine_distance(&faces[i].embedding, &faces[j].embedding);
                    if distance < threshold {
                        let weight = (1.0 - distance) * (1.0 - distance);
                        insert_top_k(&mut candidates[i], Edge { to: candidate, weight }, K_NEIGHBORS);
                    }
                }
            }
        } else {
            let step = n.div_ceil(workers);
            let hashes_ref = &hashes;
            let buckets_ref = &buckets;
            std::thread::scope(|s| {
                for (chunk_idx, out_chunk) in candidates.chunks_mut(step).enumerate() {
                    let base = chunk_idx * step;
                    s.spawn(move || {
                        for (offset, row_edges) in out_chunk.iter_mut().enumerate() {
                            let i = base + offset;
                            let Some(bucket) = buckets_ref.get(&hashes_ref[i]) else {
                                continue;
                            };
                            let fi = &faces[i];
                            for &candidate in bucket.iter().take(t_common::LSH_MAX_BUCKET_SCAN) {
                                let j = candidate as usize;
                                if j == i || fi.file_id == faces[j].file_id {
                                    continue;
                                }
                                let distance = cosine_distance(&fi.embedding, &faces[j].embedding);
                                if distance < threshold {
                                    let weight = (1.0 - distance) * (1.0 - distance);
                                    insert_top_k(row_edges, Edge { to: candidate, weight }, K_NEIGHBORS);
                                }
                            }
                        }
                    });
                }
            });
        }

        progress(ClusterProgress {
            phase: "graph".to_string(),
            current: (table + 1) * 100 / t_common::LSH_NUM_TABLES,
            total: 100,
        });
    }
    Ok(Some(candidates))
}

fn build_graph<F, C>(
    faces: &[PoolFace],
    threshold: f32,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<Option<Vec<Vec<Edge>>>, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    if faces.len() <= t_common::EXACT_KNN_MAX_FACES {
        build_exact_graph(faces, threshold, progress, is_cancelled)
    } else {
        build_lsh_graph(faces, threshold, progress, is_cancelled)
    }
}

fn run_chinese_whispers<F, C>(
    graph: &[Vec<Edge>],
    progress: &mut F,
    is_cancelled: &C,
) -> Result<Option<Vec<u32>>, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    let n = graph.len();
    let mut labels: Vec<u32> = (0..n as u32).collect();
    let mut order: Vec<usize> = (0..n).collect();
    let mut rng = rand::thread_rng();
    let mut weights = vec![0.0f32; n];
    let mut touched: Vec<usize> = Vec::new();
    const MAX_ITERATIONS: usize = 20;

    for iteration in 0..MAX_ITERATIONS {
        if is_cancelled() {
            return Ok(None);
        }
        progress(ClusterProgress {
            phase: "iterate".to_string(),
            current: iteration + 1,
            total: MAX_ITERATIONS,
        });

        let mut changed = false;
        order.shuffle(&mut rng);
        for (processed, &node) in order.iter().enumerate() {
            if processed % 4096 == 0 && is_cancelled() {
                return Ok(None);
            }
            if graph[node].is_empty() {
                continue;
            }
            touched.clear();
            for edge in &graph[node] {
                let label = labels[edge.to as usize] as usize;
                if weights[label] == 0.0 {
                    touched.push(label);
                }
                weights[label] += edge.weight;
            }

            let mut best = labels[node];
            let mut best_weight = weights[best as usize];
            for &label in &touched {
                let weight = weights[label];
                let label = label as u32;
                if weight > best_weight || (weight == best_weight && label > best) {
                    best = label;
                    best_weight = weight;
                }
            }
            for &label in &touched {
                weights[label] = 0.0;
            }
            if labels[node] != best {
                labels[node] = best;
                changed = true;
            }
        }

        if !changed {
            progress(ClusterProgress {
                phase: "converged".to_string(),
                current: iteration + 1,
                total: MAX_ITERATIONS,
            });
            break;
        }
    }
    Ok(Some(labels))
}

fn assign_clusters<F, C>(
    conn: &Connection,
    faces: &[PoolFace],
    clusters: Vec<Vec<usize>>,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<StageBOutcome, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    let mut outcome = StageBOutcome::default();
    let total_clusters = clusters.len();

    'clusters: for (cluster_index, cluster) in clusters.iter().enumerate() {
        if is_cancelled() {
            break;
        }
        progress(ClusterProgress {
            phase: "assign".to_string(),
            current: cluster_index + 1,
            total: total_clusters,
        });

        let dimension = faces[cluster[0]].embedding.len();
        let mut sum = vec![0.0f32; dimension];
        let mut successful = 0i64;
        let mut person_id: Option<i64> = None;
        let mut counted = false;

        for chunk in cluster.chunks(t_common::CLUSTER_BATCH_COMMIT_SIZE) {
            if is_cancelled() {
                break 'clusters;
            }
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            if person_id.is_none() {
                // Auto-generated people are intentionally unnamed. The UI
                // renders the localized "Unnamed" placeholder from is_named.
                tx.execute(
                    "INSERT INTO persons (name, created_at, is_named) VALUES (NULL, ?1, 0)",
                    params![now_seconds()],
                )
                .map_err(|e| e.to_string())?;
                person_id = Some(tx.last_insert_rowid());
            }
            let id = person_id.unwrap();

            for &face_index in chunk {
                let face = &faces[face_index];
                let changed = tx
                    .execute(
                        "UPDATE faces SET person_id = ?1, assignment_source = 0
                         WHERE id = ?2 AND person_id IS NULL
                           AND assignment_source = 0 AND is_ignored = 0",
                        params![id, face.face_id],
                    )
                    .map_err(|e| e.to_string())?;
                if changed == 1 {
                    for (acc, value) in sum.iter_mut().zip(face.embedding.iter()) {
                        *acc += *value;
                    }
                    successful += 1;
                }
            }

            if is_cancelled() {
                // Drop the transaction, rolling back a newly inserted person
                // as well as this final batch of face assignments.
                break 'clusters;
            }

            if successful > 0 {
                let mut centroid = sum.clone();
                normalize(&mut centroid);
                tx.execute(
                    "UPDATE persons SET centroid = ?1, centroid_count = ?2, updated_at = ?3
                     WHERE id = ?4",
                    params![
                        embedding_to_bytes(&centroid),
                        successful,
                        now_seconds(),
                        id
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;

            if !counted && successful > 0 {
                counted = true;
                outcome.created += 1;
                outcome.new_person_ids.push(id);
            }
        }

        if successful == 0 {
            if let Some(id) = person_id {
                // Every assignment lost a race with a user edit. Keep the
                // database free of the empty placeholder person.
                conn.execute(
                    "DELETE FROM persons WHERE id = ?1 AND is_named = 0
                     AND NOT EXISTS (SELECT 1 FROM faces WHERE person_id = ?1)",
                    params![id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }

    Ok(outcome)
}

fn cluster_unassigned<F, C>(
    conn: &Connection,
    faces: Vec<PoolFace>,
    threshold: f32,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<StageBOutcome, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    if faces.is_empty() {
        return Ok(StageBOutcome::default());
    }
    let Some(graph) = build_graph(&faces, threshold, progress, is_cancelled)? else {
        return Ok(StageBOutcome::default());
    };
    let Some(labels) = run_chinese_whispers(&graph, progress, is_cancelled)? else {
        return Ok(StageBOutcome::default());
    };

    let mut cluster_map: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, &label) in labels.iter().enumerate() {
        cluster_map.entry(label).or_default().push(index);
    }
    let mut clusters: Vec<Vec<usize>> = cluster_map
        .into_values()
        .filter(|cluster| cluster.len() >= t_common::MIN_SAMPLES)
        .collect();
    // HashMap order is random; sort so newly-created person ids are stable.
    clusters.sort_by_key(|cluster| cluster.iter().copied().min().unwrap_or(usize::MAX));

    assign_clusters(conn, &faces, clusters, progress, is_cancelled)
}

fn cluster_faces_on<F, C>(
    conn: &Connection,
    threshold: f32,
    progress: &mut F,
    is_cancelled: &C,
) -> Result<usize, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    if is_cancelled() {
        return Ok(0);
    }
    if !backfill_missing_centroids(conn, is_cancelled)? {
        return Ok(0);
    }
    if is_cancelled() {
        return Ok(0);
    }

    let mut persons = load_persons(conn)?;
    let rejections = load_rejections(conn)?;
    let mut file_conflicts = load_file_conflicts(conn)?;
    let new_faces = load_unassigned_faces(conn)?;

    let total_new = new_faces.len();
    let report_every = (total_new / 20).max(1);
    let mut pending: Vec<PendingAssignment> = Vec::new();
    let mut unassigned: Vec<PoolFace> = Vec::new();

    // Stage A: online assignment to existing person centroids.
    for (processed, face) in new_faces.into_iter().enumerate() {
        if processed % 256 == 0 && is_cancelled() {
            return Ok(0);
        }

        let rejected = rejections.get(&face.face_id);
        let mut best: Option<(usize, f32)> = None;
        for (person_index, person) in persons.iter().enumerate() {
            if person.count <= 0 {
                continue;
            }
            let Some(centroid) = person.centroid.as_deref() else {
                continue;
            };
            if centroid.len() != face.embedding.len() {
                continue;
            }
            if file_conflicts.contains(&(person.id, face.file_id)) {
                continue;
            }
            if rejected.is_some_and(|set| set.contains(&person.id)) {
                continue;
            }
            let distance = cosine_distance(&face.embedding, centroid);
            if best.is_none_or(|(_, best_distance)| distance < best_distance) {
                best = Some((person_index, distance));
            }
        }

        let mut assigned = false;
        if let Some((person_index, distance)) = best {
            if distance < t_common::INCREMENTAL_ASSIGN_THRESHOLD {
                let person = &mut persons[person_index];
                update_centroid_online(person, &face.embedding);
                file_conflicts.insert((person.id, face.file_id));
                pending.push(PendingAssignment {
                    face_id: face.face_id,
                    person_index,
                });
                assigned = true;

                if pending.len() >= t_common::CLUSTER_BATCH_COMMIT_SIZE
                    && !flush_stage_a(conn, &pending, &mut persons, is_cancelled)?
                {
                    return Ok(0);
                }
                if pending.len() >= t_common::CLUSTER_BATCH_COMMIT_SIZE {
                    pending.clear();
                }
            }
        }

        if !assigned {
            unassigned.push(face);
        }

        if (processed + 1) % report_every == 0 || processed + 1 == total_new {
            progress(ClusterProgress {
                phase: "incremental_assign".to_string(),
                current: processed + 1,
                total: total_new,
            });
        }
    }

    if !pending.is_empty() && !flush_stage_a(conn, &pending, &mut persons, is_cancelled)? {
        return Ok(0);
    }
    if is_cancelled() {
        return Ok(0);
    }

    // Stage B: cluster only what is still unassigned, after applying the
    // exact-or-LSH graph selection based on the remaining pool size.
    let outcome = cluster_unassigned(conn, unassigned, threshold, progress, is_cancelled)?;
    let created = outcome.created;

    if !outcome.new_person_ids.is_empty() {
        let total = outcome.new_person_ids.len();
        progress(ClusterProgress {
            phase: "thumbnail".to_string(),
            current: 0,
            total,
        });
        for (index, person_id) in outcome.new_person_ids.iter().enumerate() {
            if is_cancelled() {
                break;
            }
            // Only thumbnails for people created by this run are refreshed;
            // never recompute every person's thumbnail.
            if let Err(error) = t_sqlite::Person::update_thumbnail(*person_id) {
                eprintln!("Failed to generate thumbnail for person {}: {}", person_id, error);
            }
            if (index + 1) % 10 == 0 || index + 1 == total {
                progress(ClusterProgress {
                    phase: "thumbnail".to_string(),
                    current: index + 1,
                    total,
                });
            }
        }
    }

    Ok(created)
}

/// Incrementally cluster unassigned faces. Existing assignments (including all
/// named/manual people) are never reset or overwritten.
pub fn cluster_faces<F, C>(
    threshold: f32,
    mut progress_fn: F,
    is_cancelled_fn: C,
) -> Result<usize, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    let conn = t_sqlite::open_conn()?;
    cluster_faces_on(&conn, threshold, &mut progress_fn, &is_cancelled_fn)
}

#[cfg(test)]
mod incremental_cluster_tests {
    use super::*;
    use crate::t_sqlite::open_conn;
    use crate::t_sqlite::scan_test_support::Catalog;
    use std::time::{Duration, Instant};

    const BBOX: &str =
        r#"{"x":0.0,"y":0.0,"width":10.0,"height":10.0,"confidence":0.9}"#;

    fn fixture() -> (Catalog, i64) {
        let catalog = Catalog::new();
        let (_album, folder) = catalog.album("people", false);
        let folder_id = folder.id.unwrap();
        (catalog, folder_id)
    }

    fn add_file(conn: &Connection, folder_id: i64, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO afiles (folder_id, name, size, file_type, width, height, has_faces)
             VALUES (?1, ?2, 0, 1, 100, 100, 1)",
            params![folder_id, name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn add_person(
        conn: &Connection,
        name: Option<&str>,
        is_named: bool,
        centroid: Option<&[f32]>,
        centroid_count: i64,
    ) -> i64 {
        let centroid_bytes = centroid.map(embedding_to_bytes);
        conn.execute(
            "INSERT INTO persons
                (name, created_at, is_named, centroid, centroid_count, updated_at)
             VALUES (?1, 0, ?2, ?3, ?4, 0)",
            params![name, is_named as i64, centroid_bytes, centroid_count],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn add_face(
        conn: &Connection,
        file_id: i64,
        embedding: Option<&[f32]>,
        person_id: Option<i64>,
        assignment_source: i32,
    ) -> i64 {
        let embedding_bytes = embedding.map(embedding_to_bytes);
        conn.execute(
            "INSERT INTO faces
                (file_id, bbox, embedding, person_id, created_at,
                 assignment_source, is_ignored, embedding_version, quality_score)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, 0, 1, 0.0)",
            params![file_id, BBOX, embedding_bytes, person_id, assignment_source],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn rerun_clustering_keeps_names_and_assigns_incrementally() {
        let (_catalog, folder_id) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];
        let v2 = vec![0.0f32, 1.0, 0.0, 0.0];

        // Legacy named person: no stored centroid yet. The lazy backfill must
        // compute it before Stage A can assign the new face.
        let alice = add_person(&conn, Some("Alice"), true, None, 0);
        let alice_file = add_file(&conn, folder_id, "alice.jpg");
        add_face(&conn, alice_file, Some(&v1), Some(alice), 1);

        let auto_file = add_file(&conn, folder_id, "auto.jpg");
        let auto_person = add_person(&conn, Some("Person 1"), false, Some(&v2), 1);
        add_face(&conn, auto_file, Some(&v2), Some(auto_person), 0);

        let new_file = add_file(&conn, folder_id, "new.jpg");
        let new_face = add_face(&conn, new_file, Some(&v1), None, 0);

        let mut progress = |_progress: ClusterProgress| {};
        let created = cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut progress,
            &|| false,
        )
        .unwrap();
        assert_eq!(created, 0, "Stage A must reuse the existing person");

        let (alice_name, alice_named): (Option<String>, i64) = conn
            .query_row(
                "SELECT name, is_named FROM persons WHERE id = ?1",
                [alice],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(alice_name.as_deref(), Some("Alice"));
        assert_eq!(alice_named, 1);
        let (alice_count, alice_centroid_count): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), (SELECT centroid_count FROM persons WHERE id = ?1)
                 FROM faces WHERE person_id = ?1",
                [alice],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((alice_count, alice_centroid_count), (2, 2));
        let assigned: Option<i64> = conn
            .query_row(
                "SELECT person_id FROM faces WHERE id = ?1",
                [new_face],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(assigned, Some(alice));

        // Legacy auto-generated name is preserved too (not deleted/renamed).
        let (auto_name, auto_named): (Option<String>, i64) = conn
            .query_row(
                "SELECT name, is_named FROM persons WHERE id = ?1",
                [auto_person],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(auto_name.as_deref(), Some("Person 1"));
        assert_eq!(auto_named, 0);
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM persons", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            2
        );

        // A second incremental run is a no-op: existing names and assignments
        // survive and no "Person N" people are created by the new pipeline.
        let created_again = cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut progress,
            &|| false,
        )
        .unwrap();
        assert_eq!(created_again, 0);
        assert_eq!(
            conn.query_row(
                "SELECT name FROM persons WHERE id = ?1",
                [alice],
                |row| row.get::<_, Option<String>>(0)
            )
            .unwrap()
            .as_deref(),
            Some("Alice")
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM faces WHERE person_id = ?1",
                [alice],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn rejection_prevents_reassignment_and_new_people_are_unnamed() {
        let (_catalog, folder_id) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];

        let bob = add_person(&conn, Some("Bob"), true, Some(&v1), 1);
        let bob_file = add_file(&conn, folder_id, "bob.jpg");
        add_face(&conn, bob_file, Some(&v1), Some(bob), 1);

        let new_file = add_file(&conn, folder_id, "not-bob.jpg");
        let new_face = add_face(&conn, new_file, Some(&v1), None, 0);
        conn.execute(
            "INSERT INTO face_rejections (face_id, person_id, created_at) VALUES (?1, ?2, 0)",
            params![new_face, bob],
        )
        .unwrap();

        let mut progress = |_progress: ClusterProgress| {};
        let created = cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut progress,
            &|| false,
        )
        .unwrap();
        assert_eq!(created, 1);

        let assigned: Option<i64> = conn
            .query_row(
                "SELECT person_id FROM faces WHERE id = ?1",
                [new_face],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(assigned, Some(bob), "a rejected person must not be chosen");
        let new_person = assigned.expect("singleton pool cluster creates a person");
        let (name, is_named): (Option<String>, i64) = conn
            .query_row(
                "SELECT name, is_named FROM persons WHERE id = ?1",
                [new_person],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, None);
        assert_eq!(is_named, 0);

        // The rejection record survives, and a rerun still does not move the
        // face to Bob (assignments are no longer reset between runs).
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM face_rejections WHERE face_id = ?1 AND person_id = ?2",
                params![new_face, bob],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut progress,
            &|| false,
        )
        .unwrap();
        let assigned_again: Option<i64> = conn
            .query_row(
                "SELECT person_id FROM faces WHERE id = ?1",
                [new_face],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(assigned_again, Some(new_person));
    }

    #[test]
    fn stage_a_never_assigns_two_faces_from_one_photo_to_same_person() {
        let (_catalog, folder_id) = fixture();
        let conn = open_conn().unwrap();
        let v1 = vec![1.0f32, 0.0, 0.0, 0.0];

        let person = add_person(&conn, Some("Carol"), true, Some(&v1), 1);
        let old_file = add_file(&conn, folder_id, "old.jpg");
        add_face(&conn, old_file, Some(&v1), Some(person), 1);

        let new_file = add_file(&conn, folder_id, "group.jpg");
        let first = add_face(&conn, new_file, Some(&v1), None, 0);
        let second = add_face(&conn, new_file, Some(&v1), None, 0);

        let mut progress = |_progress: ClusterProgress| {};
        let created = cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut progress,
            &|| false,
        )
        .unwrap();
        assert_eq!(created, 1);

        let first_person: Option<i64> = conn
            .query_row("SELECT person_id FROM faces WHERE id = ?1", [first], |row| {
                row.get(0)
            })
            .unwrap();
        let second_person: Option<i64> = conn
            .query_row("SELECT person_id FROM faces WHERE id = ?1", [second], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(first_person, Some(person));
        assert!(second_person.is_some());
        assert_ne!(second_person, Some(person));
    }

    #[test]
    fn unassigned_pool_over_5000_uses_lsh_and_finds_similar_faces() {
        const FACE_COUNT: usize = t_common::EXACT_KNN_MAX_FACES + 1;
        let mut faces = Vec::with_capacity(FACE_COUNT);
        for index in 0..FACE_COUNT {
            let mut embedding = vec![0.0f32; 16];
            // Two well-separated people, with distinct files per face.
            embedding[index % 2] = 1.0;
            embedding[2 + index % 4] = 0.001;
            normalize(&mut embedding);
            faces.push(PoolFace {
                face_id: index as i64,
                file_id: index as i64,
                embedding,
            });
        }

        let graph = build_graph(
            &faces,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut |_progress: ClusterProgress| {},
            &|| false,
        )
        .unwrap()
        .expect("not cancelled");
        assert_eq!(graph.len(), FACE_COUNT);
        let mut edge_count = 0usize;
        for (node, edges) in graph.iter().enumerate() {
            for edge in edges {
                edge_count += 1;
                assert_eq!(
                    node % 2,
                    edge.to as usize % 2,
                    "LSH edges must not connect the two well-separated people"
                );
            }
        }
        assert!(edge_count > 0, "LSH should find the obvious neighbours");
    }

    /// Minimal in-memory schema for the large-library performance check. The
    /// incremental path only loads unassigned faces, so 300k already-assigned
    /// rows never have to enter memory.
    fn performance_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE persons (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT, created_at INTEGER, is_named INTEGER NOT NULL DEFAULT 0,
                 centroid BLOB, centroid_count INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER
             );
             CREATE TABLE faces (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file_id INTEGER NOT NULL, bbox TEXT, embedding BLOB,
                 person_id INTEGER, created_at INTEGER,
                 assignment_source INTEGER NOT NULL DEFAULT 0,
                 is_ignored INTEGER NOT NULL DEFAULT 0,
                 embedding_version INTEGER NOT NULL DEFAULT 1,
                 quality_score REAL NOT NULL DEFAULT 0.0
             );
             CREATE TABLE face_rejections (
                 face_id INTEGER NOT NULL, person_id INTEGER NOT NULL,
                 created_at INTEGER NOT NULL, PRIMARY KEY (face_id, person_id)
             );
             CREATE INDEX idx_faces_unassigned
                 ON faces(person_id, is_ignored) WHERE person_id IS NULL AND is_ignored = 0;
             CREATE INDEX idx_faces_person_ignored ON faces(person_id, is_ignored);
             CREATE INDEX idx_faces_file_id ON faces(file_id);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn incremental_add_1000_faces_to_300k_library_is_under_10_seconds() {
        let conn = performance_conn();
        const PERSON_COUNT: usize = 100;
        const EXISTING_FACES: usize = 300_000;
        const NEW_FACES: usize = 1_000;

        let mut person_ids = Vec::with_capacity(PERSON_COUNT);
        let mut person_vectors = Vec::with_capacity(PERSON_COUNT);
        for index in 0..PERSON_COUNT {
            let mut vector = vec![0.0f32; 512];
            vector[index] = 1.0;
            conn.execute(
                "INSERT INTO persons (name, is_named, centroid, centroid_count)
                 VALUES (?1, 1, ?2, 3000)",
                params![format!("Person{index}"), embedding_to_bytes(&vector)],
            )
            .unwrap();
            person_ids.push(conn.last_insert_rowid());
            person_vectors.push(vector);
        }

        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut insert =
                tx.prepare("INSERT INTO faces (file_id, person_id) VALUES (?1, ?2)")
                    .unwrap();
            for index in 0..EXISTING_FACES {
                insert
                    .execute(params![(index % 1000) as i64 + 1, person_ids[index % PERSON_COUNT]])
                    .unwrap();
            }
        }
        tx.commit().unwrap();

        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO faces (file_id, embedding, person_id)
                     VALUES (?1, ?2, NULL)",
                )
                .unwrap();
            for index in 0..NEW_FACES {
                let person_index = index % PERSON_COUNT;
                insert
                    .execute(params![
                        1_000_000 + index as i64,
                        embedding_to_bytes(&person_vectors[person_index])
                    ])
                    .unwrap();
            }
        }
        tx.commit().unwrap();

        let started = Instant::now();
        let created = cluster_faces_on(
            &conn,
            t_common::CLUSTER_DISTANCE_THRESHOLD,
            &mut |_progress: ClusterProgress| {},
            &|| false,
        )
        .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(created, 0, "all new faces should attach to existing centroids");
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM faces WHERE person_id IS NOT NULL",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            (EXISTING_FACES + NEW_FACES) as i64
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM persons", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            PERSON_COUNT as i64
        );
        assert!(
            elapsed < Duration::from_secs(10),
            "incremental Stage A took {:?} for 300k faces / 1000 new",
            elapsed
        );
    }
}
