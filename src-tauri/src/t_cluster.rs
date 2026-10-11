use crate::t_common;
use crate::t_sqlite::{ClusterFaceRow, ClusterWriteBack, Face};
use rand::seq::SliceRandom;
use rusqlite::Connection;
use std::collections::HashMap;

/// Clustering progress information
#[derive(Clone, serde::Serialize)]
pub struct ClusterProgress {
    pub phase: String, // "graph", "iterate", "converged", "assign", "thumbnail"
    pub current: usize,
    pub total: usize,
}

/// Calculate cosine distance between two PRE-PARSED embeddings
/// Distance = 1.0 - Cosine Similarity
/// NOTE: Assumes input vectors are already normalized!
fn cosine_distance(emb1: &[f32], emb2: &[f32]) -> f32 {
    // Dot product of normalized vectors = cosine similarity
    let dot_product: f32 = emb1.iter().zip(emb2.iter()).map(|(x, y)| x * y).sum();

    // Clamp similarity to [-1.0, 1.0] to handle floating point errors
    let similarity = dot_product.clamp(-1.0, 1.0);
    1.0 - similarity
}

/// Helper: Parse raw byte embedding to normalized f32 vector
fn parse_embedding(bytes: &[u8]) -> Option<Vec<f32>> {
    // Embedding bytes should be tightly packed f32 values.
    // If not, skip this embedding instead of panicking.
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let emb_vec: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| {
            let arr = [chunk[0], chunk[1], chunk[2], chunk[3]];
            f32::from_le_bytes(arr)
        })
        .collect();

    // Normalize
    let norm: f32 = emb_vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        Some(emb_vec.iter().map(|x| x / norm).collect())
    } else {
        None
    }
}

/// Edge in the similarity graph
#[derive(Clone)]
struct Edge {
    to: usize,   // Target node index
    weight: f32, // Edge weight (similarity = 1 - distance)
}

/// Insert edge into candidate list, maintaining at most max_edges entries sorted by weight descending.
/// If list is full and new weight is smaller than the smallest, it is dropped.
fn insert_top_k(candidates: &mut Vec<(usize, f32)>, edge: (usize, f32), max_edges: usize) {
    if candidates.len() < max_edges {
        candidates.push(edge);
        candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        // Find the smallest weight (last element after sort)
        if let Some(&(_, min_weight)) = candidates.last() {
            if edge.1 > min_weight {
                candidates.pop();
                candidates.push(edge);
                candidates
                    .sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            }
        }
    }
}

/// Which faces a clustering run is allowed to re-group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClusterScope {
    /// Faces no person owns yet - the ones a scan has just detected. Everything else keeps
    /// its owner, so a re-scan can only ever add to the library.
    Unassigned,
    /// Every face the user has not locked. Locked faces keep their owner.
    Unlocked,
}

impl ClusterScope {
    fn covers(self, row: &ClusterFaceRow) -> bool {
        match self {
            Self::Unassigned => row.person_id.is_none(),
            Self::Unlocked => !row.locked,
        }
    }
}

/// What one clustering run did.
#[derive(Debug, Default)]
pub struct ClusterOutcome {
    /// Faces that changed owner.
    pub assigned_faces: usize,
    /// Persons this run created.
    pub created_persons: usize,
    /// Persons left afterwards (the sidebar lists only persons that have faces).
    pub total_persons: usize,
    /// True when the user cancelled before anything was written.
    pub cancelled: bool,
}

/// Place the faces a scan has just detected: every group joins the person it looks most
/// like, or becomes a person of its own.
///
/// Faces that already have an owner are never touched, which is what makes re-scanning
/// safe: manual merges, splits and renames survive it.
pub fn assign_new_faces<F, C>(
    threshold: f32,
    progress_fn: F,
    is_cancelled_fn: C,
) -> Result<ClusterOutcome, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    let conn = crate::t_sqlite::open_conn()?;
    run_clustering(
        &conn,
        ClusterScope::Unassigned,
        threshold,
        progress_fn,
        is_cancelled_fn,
    )
}

/// Re-group every face the user has not locked.
///
/// Persons are not carried over: unlocked faces are grouped from scratch and any group
/// that looks like a locked person joins it. Locking a person - or a single face - is how
/// the user keeps their work out of this run.
pub fn recluster_unlocked<F, C>(
    threshold: f32,
    progress_fn: F,
    is_cancelled_fn: C,
) -> Result<ClusterOutcome, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    let conn = crate::t_sqlite::open_conn()?;
    run_clustering(
        &conn,
        ClusterScope::Unlocked,
        threshold,
        progress_fn,
        is_cancelled_fn,
    )
}

/// The clustering pipeline itself, against a caller-provided database.
///
/// Memory-optimized:
/// 1. Uses slim face rows (id, file_id, embedding) instead of full Face structs
/// 2. Prunes candidate edges to Top-K during build (not after), bounding memory at N * K_NEIGHBORS
/// 3. Pre-parses all embeddings once to avoid allocations in inner loop
/// 4. Persists its result in one transaction, so a cancel or an error leaves the library
///    exactly as it was
pub fn run_clustering<F, C>(
    conn: &Connection,
    scope: ClusterScope,
    threshold: f32,
    mut progress_fn: F,
    is_cancelled_fn: C,
) -> Result<ClusterOutcome, String>
where
    F: FnMut(ClusterProgress),
    C: Fn() -> bool,
{
    const K_NEIGHBORS: usize = t_common::K_NEIGHBORS;

    // 1. Split the library into the faces this run may re-group and the ones that stay
    //    put. The latter double as the reference every new group is matched against.
    let rows = Face::get_cluster_rows_on(conn)?;
    let (free, fixed): (Vec<ClusterFaceRow>, Vec<ClusterFaceRow>) =
        rows.into_iter().partition(|row| scope.covers(row));
    if free.is_empty() {
        // A re-scan with nothing new to place must not touch the library at all.
        return Ok(ClusterOutcome::default());
    }

    // 2. Compact list of the faces that can be compared - (face_id, file_id) plus its
    //    parsed embedding. Without an embedding there is nothing to compare, so such a
    //    face simply keeps the owner it has.
    let mut slim_faces: Vec<(i64, i64)> = Vec::with_capacity(free.len());
    let mut parsed_embeddings: Vec<Option<Vec<f32>>> = Vec::with_capacity(free.len());
    for row in &free {
        let embedding = row.embedding.as_deref().and_then(parse_embedding);
        if embedding.is_some() {
            slim_faces.push((row.id, row.file_id));
            parsed_embeddings.push(embedding);
        }
    }
    let n = slim_faces.len();
    if n == 0 {
        return Ok(ClusterOutcome::default());
    }

    // 3. Build K-NN Graph with early Top-K pruning
    //    candidate_lists memory is bounded at N * K_NEIGHBORS entries
    let mut candidate_lists: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let total_pairs = n.saturating_mul(n.saturating_sub(1)) / 2;
    let mut pairs_done: usize = 0;
    let mut last_pct = 0;

    for i in 0..n {
        // Check for cancellation
        if is_cancelled_fn() {
            return Ok(ClusterOutcome {
                cancelled: true,
                ..Default::default()
            });
        }

        if let Some(emb_i) = &parsed_embeddings[i] {
            for j in (i + 1)..n {
                if let Some(emb_j) = &parsed_embeddings[j] {
                    // Faces in the same file cannot be edges (prevents merging distinct people in same photo)
                    if slim_faces[i].1 == slim_faces[j].1 {
                        pairs_done += 1;
                        continue;
                    }

                    let dist = cosine_distance(emb_i, emb_j);

                    if dist < threshold {
                        let weight = 1.0 - dist;
                        // Square weight to punish weak links further
                        let adjusted_weight = weight * weight;

                        insert_top_k(&mut candidate_lists[i], (j, adjusted_weight), K_NEIGHBORS);
                        insert_top_k(&mut candidate_lists[j], (i, adjusted_weight), K_NEIGHBORS);
                    }
                }
                pairs_done += 1;
            }
        } else {
            pairs_done += n.saturating_sub(i + 1);
        }

        // Report progress every 5%
        let current_pct = if total_pairs > 0 {
            pairs_done * 100 / total_pairs
        } else {
            100
        };
        if current_pct >= last_pct + 5 || pairs_done == total_pairs {
            progress_fn(ClusterProgress {
                phase: "graph".to_string(),
                current: current_pct,
                total: 100,
            });
            last_pct = current_pct;
        }
    }

    // 4. Build final graph from pruned candidate lists (edges already Top-K)
    let mut graph: Vec<Vec<Edge>> = vec![Vec::new(); n];

    for (i, candidates) in candidate_lists.iter().enumerate() {
        for &(to, weight) in candidates {
            graph[i].push(Edge { to, weight });
        }
    }

    // Free the graph-building allocations before Chinese Whispers. The parsed embeddings
    // stay: they are needed again to match every group against the persons that stay put.
    drop(candidate_lists);

    // 5. Run Chinese Whispers Algorithm
    let mut labels: Vec<usize> = (0..n).collect();
    let mut order: Vec<usize> = (0..n).collect();
    let mut rng = rand::thread_rng();
    let max_iterations = 20;

    for iter in 0..max_iterations {
        // Check for cancellation
        if is_cancelled_fn() {
            return Ok(ClusterOutcome {
                cancelled: true,
                ..Default::default()
            });
        }

        let mut changed = false;

        progress_fn(ClusterProgress {
            phase: "iterate".to_string(),
            current: iter + 1,
            total: max_iterations,
        });

        order.shuffle(&mut rng);

        for &node in &order {
            if graph[node].is_empty() {
                continue;
            }

            // Count weighted votes
            let mut label_weights: HashMap<usize, f32> = HashMap::new();
            for edge in &graph[node] {
                let neighbor_label = labels[edge.to];
                *label_weights.entry(neighbor_label).or_insert(0.0) += edge.weight;
            }

            // Find best label
            let best_label = label_weights
                .into_iter()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .map(|(label, _)| label)
                .unwrap_or(labels[node]);

            if labels[node] != best_label {
                labels[node] = best_label;
                changed = true;
            }
        }

        if !changed {
            progress_fn(ClusterProgress {
                phase: "converged".to_string(),
                current: iter + 1,
                total: max_iterations,
            });
            break;
        }
    }

    // 6. Collect clusters
    let mut cluster_map: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &label) in labels.iter().enumerate() {
        cluster_map.entry(label).or_default().push(i);
    }
    drop(graph);
    drop(labels);
    drop(order);

    // 7. Drop groups too small to make a person. Their faces keep whatever owner they
    //    have: there is no evidence to place them anywhere else.
    const MIN_SAMPLES: usize = t_common::MIN_SAMPLES;
    let valid_clusters: Vec<Vec<usize>> = cluster_map
        .into_iter()
        .map(|(_, face_indices)| face_indices)
        .filter(|face_indices| face_indices.len() >= MIN_SAMPLES)
        .collect();

    let total_clusters = valid_clusters.len();

    // 8. Match every group against the persons that stay put: a group that looks like one
    //    of them joins it, every other group becomes a new person.
    let references = reference_persons(&fixed);
    let mut writeback = ClusterWriteBack::default();

    for (cluster_idx, cluster_face_indices) in valid_clusters.into_iter().enumerate() {
        if is_cancelled_fn() {
            return Ok(ClusterOutcome {
                cancelled: true,
                ..Default::default()
            });
        }

        progress_fn(ClusterProgress {
            phase: "assign".to_string(),
            current: cluster_idx + 1,
            total: total_clusters,
        });

        let owner = centroid_of(&cluster_face_indices, &parsed_embeddings)
            .and_then(|centroid| nearest_person(&centroid, &references, threshold));

        match owner {
            Some(person_id) => {
                for face_idx in cluster_face_indices {
                    writeback.joins.push((slim_faces[face_idx].0, person_id));
                }
            }
            None => writeback.creates.push(
                cluster_face_indices
                    .iter()
                    .map(|face_idx| slim_faces[*face_idx].0)
                    .collect(),
            ),
        }
    }

    drop(slim_faces);
    drop(parsed_embeddings);

    // 9. Persist the result in one go, then refresh the thumbnails it invalidated
    progress_fn(ClusterProgress {
        phase: "thumbnail".to_string(),
        current: 0,
        total: total_clusters,
    });

    let result = Face::apply_clustering_on(conn, &writeback)?;

    progress_fn(ClusterProgress {
        phase: "thumbnail".to_string(),
        current: total_clusters,
        total: total_clusters,
    });

    Ok(ClusterOutcome {
        assigned_faces: result.assigned_faces,
        created_persons: result.created_persons,
        total_persons: result.persons,
        cancelled: false,
    })
}

/// One normalized centroid per person that stays put, built from that person's faces.
fn reference_persons(fixed: &[ClusterFaceRow]) -> Vec<(i64, Vec<f32>)> {
    let mut sums: HashMap<i64, (Vec<f32>, usize)> = HashMap::new();
    for row in fixed {
        let Some(person_id) = row.person_id else { continue };
        let Some(embedding) = row.embedding.as_deref().and_then(parse_embedding) else {
            continue;
        };
        let entry = sums
            .entry(person_id)
            .or_insert_with(|| (vec![0.0; embedding.len()], 0));
        if entry.0.len() != embedding.len() {
            continue; // embeddings of different lengths cannot be averaged
        }
        for (slot, value) in entry.0.iter_mut().zip(embedding.iter()) {
            *slot += *value;
        }
        entry.1 += 1;
    }

    sums.into_iter()
        .map(|(person_id, (mut sum, count))| {
            let divisor = count.max(1) as f32;
            for value in sum.iter_mut() {
                *value /= divisor;
            }
            normalize(&mut sum);
            (person_id, sum)
        })
        .collect()
}

/// The normalized centre of a group of faces.
fn centroid_of(cluster: &[usize], embeddings: &[Option<Vec<f32>>]) -> Option<Vec<f32>> {
    let mut sum: Option<Vec<f32>> = None;
    let mut count = 0usize;
    for face_idx in cluster {
        let Some(embedding) = embeddings[*face_idx].as_ref() else {
            continue;
        };
        match sum.as_mut() {
            Some(acc) if acc.len() == embedding.len() => {
                for (slot, value) in acc.iter_mut().zip(embedding.iter()) {
                    *slot += *value;
                }
            }
            Some(_) => continue, // embeddings of different lengths cannot be averaged
            None => sum = Some(embedding.clone()),
        }
        count += 1;
    }

    let mut centroid = sum?;
    let divisor = count.max(1) as f32;
    for value in centroid.iter_mut() {
        *value /= divisor;
    }
    normalize(&mut centroid);
    Some(centroid)
}

/// The person a group of faces looks like, when it is close enough to claim one.
///
/// Deliberately strict: a group that matches nobody becomes a new person, which the user
/// can merge later - wrongly joining two people is much harder to notice and undo.
fn nearest_person(centroid: &[f32], references: &[(i64, Vec<f32>)], threshold: f32) -> Option<i64> {
    references
        .iter()
        .filter(|(_, reference)| reference.len() == centroid.len())
        .map(|(person_id, reference)| (*person_id, cosine_distance(centroid, reference)))
        .filter(|(_, distance)| *distance < threshold)
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(person_id, _)| person_id)
}

/// Scale a vector to unit length, so dot products are cosine similarities.
fn normalize(vector: &mut [f32]) {
    let norm: f32 = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in vector.iter_mut() {
            *value /= norm;
        }
    }
}

#[cfg(test)]
mod clustering_tests {
    use super::*;
    use rusqlite::params;

    /// A 2-D stand-in for a face embedding: the direction carries the person, so two faces
    /// at a small angle belong together and a face pointing elsewhere is a different one.
    fn embedding(angle_deg: f32) -> Vec<u8> {
        let angle = angle_deg.to_radians();
        vec![angle.cos(), angle.sin()]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn fixture(rows: &[(i64, i64, f32, Option<i64>, bool)]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE persons (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT, cover_face_id INTEGER, thumbnail BLOB, created_at INTEGER
             );
             CREATE TABLE faces (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file_id INTEGER NOT NULL, bbox TEXT, embedding BLOB,
                 person_id INTEGER, locked INTEGER NOT NULL DEFAULT 0, created_at INTEGER
             );",
        )
        .unwrap();
        for (id, file_id, angle, person_id, locked) in rows {
            add_face(&conn, *id, *file_id, *angle, *person_id, *locked);
        }
        conn
    }

    fn add_face(
        conn: &Connection,
        id: i64,
        file_id: i64,
        angle_deg: f32,
        person_id: Option<i64>,
        locked: bool,
    ) {
        conn.execute(
            "INSERT INTO faces (id, file_id, bbox, embedding, person_id, locked, created_at)
             VALUES (?1, ?2, '{}', ?3, ?4, ?5, 0)",
            params![id, file_id, embedding(angle_deg), person_id, locked as i64],
        )
        .unwrap();
        if let Some(person_id) = person_id {
            conn.execute(
                "INSERT OR IGNORE INTO persons (id, name, created_at) VALUES (?1, NULL, 0)",
                params![person_id],
            )
            .unwrap();
        }
    }

    fn owner_of(conn: &Connection, face_id: i64) -> Option<i64> {
        conn.query_row(
            "SELECT person_id FROM faces WHERE id = ?1",
            params![face_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn person_ids(conn: &Connection) -> Vec<i64> {
        let mut stmt = conn.prepare("SELECT id FROM persons ORDER BY id").unwrap();
        let ids = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<i64>, _>>()
            .unwrap();
        ids
    }

    fn run(conn: &Connection, scope: ClusterScope) -> ClusterOutcome {
        run_clustering(conn, scope, 0.4, |_| {}, || false).unwrap()
    }

    #[test]
    fn re_scanning_without_new_faces_leaves_the_library_alone() {
        let conn = fixture(&[
            (1, 1, 0.0, Some(1), false),
            (2, 2, 5.0, Some(1), false),
            (3, 3, 90.0, Some(2), false),
        ]);

        let outcome = run(&conn, ClusterScope::Unassigned);

        assert_eq!(outcome.assigned_faces, 0);
        assert_eq!(owner_of(&conn, 1), Some(1));
        assert_eq!(owner_of(&conn, 2), Some(1));
        assert_eq!(owner_of(&conn, 3), Some(2));
        assert_eq!(person_ids(&conn), vec![1, 2]);
    }

    /// The regression this whole change is about: a person the user built by hand (here by
    /// merging two groups that look quite different) must survive the next face scan.
    #[test]
    fn a_merged_person_survives_a_re_scan() {
        let conn = fixture(&[
            (1, 1, 0.0, Some(1), false),
            (2, 2, 4.0, Some(1), false),
            (3, 3, 60.0, Some(1), false),
            (4, 4, 64.0, Some(1), false),
        ]);
        add_face(&conn, 5, 5, 2.0, None, false);

        run(&conn, ClusterScope::Unassigned);

        assert_eq!(owner_of(&conn, 1), Some(1));
        assert_eq!(owner_of(&conn, 3), Some(1));
        assert_eq!(owner_of(&conn, 5), Some(1), "the new face joins the person it looks like");
        assert_eq!(person_ids(&conn), vec![1]);
    }

    #[test]
    fn a_new_face_that_matches_nobody_gets_its_own_person() {
        let conn = fixture(&[
            (1, 1, 0.0, Some(7), false),
            (2, 2, 5.0, Some(7), false),
            (3, 3, 90.0, None, false),
        ]);

        let outcome = run(&conn, ClusterScope::Unassigned);

        assert_eq!(outcome.created_persons, 1);
        let new_person = owner_of(&conn, 3).expect("the new face was placed");
        assert_ne!(new_person, 7, "a face looking nothing like person 7 must not join it");
        assert_eq!(owner_of(&conn, 1), Some(7));
        assert_eq!(person_ids(&conn).len(), 2);
    }

    #[test]
    fn only_unlocked_faces_are_re_grouped() {
        let conn = fixture(&[
            (1, 1, 0.0, Some(1), false),
            (2, 2, 3.0, Some(1), false),
            (3, 3, 60.0, Some(2), false),
            (4, 4, 63.0, Some(2), false),
            (5, 5, 150.0, Some(3), true),
            (6, 6, 153.0, Some(3), true),
        ]);

        let outcome = run(&conn, ClusterScope::Unlocked);

        // the locked person keeps its faces, and even keeps its row
        assert_eq!(owner_of(&conn, 5), Some(3));
        assert_eq!(owner_of(&conn, 6), Some(3));
        assert!(person_ids(&conn).contains(&3));
        // the unlocked faces were grouped again from scratch
        assert_eq!(outcome.created_persons, 2);
        assert_eq!(owner_of(&conn, 1), owner_of(&conn, 2));
        assert_eq!(owner_of(&conn, 3), owner_of(&conn, 4));
        assert_ne!(owner_of(&conn, 2), owner_of(&conn, 4));
    }

    #[test]
    fn a_cancelled_run_writes_nothing_at_all() {
        let conn = fixture(&[
            (1, 1, 0.0, Some(1), false),
            (2, 2, 5.0, Some(1), false),
            (3, 3, 90.0, Some(2), true),
        ]);

        let outcome = run_clustering(&conn, ClusterScope::Unlocked, 0.4, |_| {}, || true).unwrap();

        assert!(outcome.cancelled);
        assert_eq!(owner_of(&conn, 1), Some(1));
        assert_eq!(owner_of(&conn, 3), Some(2));
        assert_eq!(person_ids(&conn), vec![1, 2]);
    }

    #[test]
    fn auto_generated_names_do_not_repeat_an_existing_one() {
        let conn = fixture(&[(1, 1, 90.0, None, false)]);
        conn.execute(
            "INSERT INTO persons (id, name, created_at) VALUES (4, 'Person 4', 0)",
            [],
        )
        .unwrap();

        run(&conn, ClusterScope::Unassigned);

        let name: String = conn
            .query_row(
                "SELECT name FROM persons ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            name,
            format!("{} 5", t_common::AUTO_PERSON_NAME_PREFIX)
        );
    }

    #[test]
    fn persons_left_without_faces_are_removed() {
        let conn = fixture(&[(1, 1, 0.0, Some(1), false), (2, 2, 5.0, Some(1), false)]);
        conn.execute(
            "INSERT INTO persons (id, name, created_at) VALUES (9, 'Nobody', 0)",
            [],
        )
        .unwrap();

        run(&conn, ClusterScope::Unlocked);

        let ids = person_ids(&conn);
        assert_eq!(ids.len(), 1, "empty persons are cleaned up");
        assert_eq!(owner_of(&conn, 1), Some(ids[0]));
        assert_eq!(owner_of(&conn, 2), Some(ids[0]));
    }
}
