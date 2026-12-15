use hnsw_rs::prelude::{DistCosine, Hnsw};
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::Instant,
};
fn vector(seed: u64, dim: usize) -> Vec<f32> {
    let mut x = seed | 1;
    (0..dim)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let v = x.wrapping_mul(0x2545F4914F6CDD1D);
            ((v >> 40) as f32) / ((1u64 << 24) as f32) * 4.0 - 2.0
        })
        .collect()
}
// A hash chooses a bucket only. Equality uses every f32 bit and length.
fn group_vectors(corpus: &[Vec<f32>], force_collision: bool) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    for (id, v) in corpus.iter().enumerate() {
        let mut h = DefaultHasher::new();
        for x in v {
            x.to_bits().hash(&mut h);
        }
        let hash = if force_collision { 0 } else { h.finish() };
        let bucket = buckets.entry(hash).or_default();
        let found = bucket.iter().copied().find(|&g| {
            let rep = &corpus[groups[g][0]];
            rep.len() == v.len() && rep.iter().zip(v).all(|(a, b)| a.to_bits() == b.to_bits())
        });
        if let Some(g) = found {
            groups[g].push(id);
        } else {
            bucket.push(groups.len());
            groups.push(vec![id]);
        }
    }
    groups
}

// Mutable grouping prototype. Changing a group invalidates any graph built from
// it; callers must use exact scoring until they build and validate a new graph.
#[derive(Default)]
struct MutableGroups {
    groups: HashMap<Vec<u32>, HashSet<usize>>,
    by_id: HashMap<usize, Vec<u32>>,
    graph_valid: bool,
}

impl MutableGroups {
    fn upsert(&mut self, id: usize, value: &[f32]) {
        let key: Vec<_> = value.iter().map(|x| x.to_bits()).collect();
        if self.by_id.get(&id) == Some(&key) {
            return;
        }
        self.remove(id);
        self.groups.entry(key.clone()).or_default().insert(id);
        self.by_id.insert(id, key);
        self.graph_valid = false;
    }
    fn remove(&mut self, id: usize) {
        if let Some(key) = self.by_id.remove(&id) {
            let group = self.groups.get_mut(&key).unwrap();
            group.remove(&id);
            if group.is_empty() {
                self.groups.remove(&key);
            }
            self.graph_valid = false;
        }
    }
    fn exact(&self, query: &[f32], threshold: f32) -> HashSet<usize> {
        let qnorm = query.iter().map(|v| v * v).sum::<f32>().sqrt();
        self.groups
            .iter()
            .filter(|(key, _)| {
                if qnorm == 0.0 || key.len() != query.len() {
                    return false;
                }
                let values: Vec<_> = key.iter().map(|v| f32::from_bits(*v)).collect();
                let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
                norm != 0.0
                    && query.iter().zip(values).map(|(a, b)| a * b).sum::<f32>() / (qnorm * norm)
                        > threshold
            })
            .flat_map(|(_, ids)| ids.iter().copied())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mutations_match_ungrouped_exact_search() {
        let mut groups = MutableGroups::default();
        let mut reference: HashMap<usize, Vec<f32>> = HashMap::new();
        let changes = [
            (1, Some(vec![1.0, 0.0])),
            (2, Some(vec![1.0, 0.0])),
            (3, Some(vec![0.0, 1.0])),
            (1, Some(vec![0.0, 1.0])),
            (2, None),
            (3, None),
            (1, None),
            (1, Some(vec![1.0, 0.0])),
        ];
        for (id, value) in changes {
            groups.graph_valid = true;
            match value {
                Some(v) => {
                    groups.upsert(id, &v);
                    reference.insert(id, v);
                }
                None => {
                    groups.remove(id);
                    reference.remove(&id);
                }
            }
            assert!(!groups.graph_valid);
            for query in [&[1.0, 0.0][..], &[0.0, 1.0][..]] {
                let expected: HashSet<_> = reference
                    .iter()
                    .filter_map(|(id, v)| {
                        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                        (query.iter().zip(v).map(|(a, b)| a * b).sum::<f32>() / norm > 0.5)
                            .then_some(*id)
                    })
                    .collect();
                assert_eq!(groups.exact(query, 0.5), expected);
            }
        }
        assert_eq!(groups.groups.len(), 1);
        assert_eq!(groups.by_id.len(), 1);
    }

    #[test]
    fn identical_vectors_are_expanded_back_to_every_id() {
        let corpus = vec![vec![1.0_f32; 32]; 4096];
        let groups = group_vectors(&corpus, false);
        assert_eq!(groups.len(), 1);
        let h = Hnsw::<f32, DistCosine>::new(16, 1, 16, 200, DistCosine {});
        h.insert((&corpus[groups[0][0]], 0));
        let ids: HashSet<_> = h
            .search(&corpus[0], 1, 200)
            .iter()
            .flat_map(|neighbor| groups[neighbor.d_id].iter().copied())
            .collect();
        assert_eq!(ids, (0..4096).collect());
    }

    #[test]
    fn collisions_and_float_bits_are_handled_without_merging_distinct_vectors() {
        let nan = f32::from_bits(0x7fc00001);
        let vectors = vec![
            vec![0.0],
            vec![-0.0],
            vec![0.0],
            vec![0.0, 1.0],
            vec![nan],
            vec![nan],
            vec![f32::from_bits(0x7fc00002)],
        ];
        assert_eq!(
            group_vectors(&vectors, true),
            vec![vec![0, 2], vec![1], vec![3], vec![4, 5], vec![6]]
        );
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let n: usize = args[1].parse().unwrap();
    let mode = &args[2];
    let dim = 128;
    let corpus: Vec<_> = (0..n)
        .map(|i| {
            vector(
                1000 + match mode.as_str() {
                    "same" => 0,
                    "pairs" => i as u64,
                    _ => 2 * i as u64,
                },
                dim,
            )
        })
        .collect();
    let start = Instant::now();
    let groups = group_vectors(&corpus, false);
    let group_s = start.elapsed().as_secs_f64();
    let h = Hnsw::<f32, DistCosine>::new(16, groups.len(), 16, 200, DistCosine {});
    let data: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (&corpus[g[0]], i))
        .collect();
    let start = Instant::now();
    h.insert((data[0].0, data[0].1));
    h.parallel_insert(&data[1..]);
    let build_s = start.elapsed().as_secs_f64();
    let mut worst = 1.0f64;
    let mut mean = 0.0;
    let mut elapsed = 0.0;
    let mut exact_elapsed = 0.0;
    let mut count = 0;
    for qi in 0..40 {
        let q = if mode == "same" {
            corpus[0].clone()
        } else {
            vector(1_000_000_000 + 2 * qi, dim)
        };
        if mode != "same" {
            assert!(
                corpus
                    .iter()
                    .all(|v| v.iter().zip(&q).any(|(a, b)| a.to_bits() != b.to_bits())),
                "query overlaps corpus"
            );
        }
        let norm = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        let exact_start = Instant::now();
        let exact: Vec<_> = corpus
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let dot = q.iter().zip(v).map(|(a, b)| a * b).sum::<f32>();
                let vn = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                (dot / (norm * vn) > 0.2).then_some(i)
            })
            .collect();
        exact_elapsed += exact_start.elapsed().as_secs_f64();
        if exact.is_empty() {
            continue;
        }
        let t = Instant::now();
        let c = h.search(&q, 2048.min(groups.len()), 2048);
        let hits: HashSet<_> = c
            .iter()
            .flat_map(|a| groups[a.d_id].iter().copied())
            .collect();
        elapsed += t.elapsed().as_secs_f64();
        let recall = exact.iter().filter(|i| hits.contains(i)).count() as f64 / exact.len() as f64;
        worst = worst.min(recall);
        mean += recall;
        count += 1;
    }
    let found = h.search(&corpus[0], groups.len(), groups.len()).len();
    println!(
        "mode={mode} n={n} groups={} group_s={group_s:.3} build_s={build_s:.3} full_reachable={found}/{} queries={count} mean={:.4} worst={worst:.4} candidate_expand_ms={:.3} exact_scan_avg_ms={:.3}",
        groups.len(),
        groups.len(),
        mean / count.max(1) as f64,
        elapsed * 1000.0 / count.max(1) as f64,
        exact_elapsed * 1000.0 / 40.0
    );
}
