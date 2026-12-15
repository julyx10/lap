"""Measure how many vectors a rigorous low-dimensional bound can skip.

Read-only. Uses the image embeddings of the production library as both corpus and
queries (image-to-image search), at the thresholds the app actually uses.

For unit vectors x, q with mean m, c = x - m:
  <q, x> = <c_q, c_x> + <q, m> + <x, m> - |m|^2
  <c_q, c_x> = <V c_q, V c_x> + <r_q, r_x>  <=  <V c_q, V c_x> + |r_q| |r_x|
The last step is Cauchy-Schwarz, so the bound is exact: any vector whose upper
bound is at or below the threshold cannot be a match.
"""
import os
import sqlite3
import sys
import time

os.environ.setdefault("OMP_NUM_THREADS", "4")
import numpy as np

DB = sys.argv[1]
DIMS = [int(v) for v in (sys.argv[2].split(",") if len(sys.argv) > 2 else ["32", "64", "128", "256"])]
THRESHOLDS = [float(v) for v in os.environ.get('THRESHOLDS', '0.32,0.29,0.26,0.255').split(',')]
QUERIES = 300
EPS = 1e-4  # keep the bound conservative against float rounding


def load():
    con = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    rows = con.execute("SELECT id, embeds FROM afiles WHERE embeds IS NOT NULL").fetchall()
    con.close()
    ids = np.array([r[0] for r in rows], dtype=np.int64)
    dim = len(rows[0][1]) // 4
    x = np.array([np.frombuffer(r[1], dtype="<f4") for r in rows], dtype=np.float32)
    return ids, x, dim


def main():
    t0 = time.time()
    ids, x, dim = load()
    n = x.shape[0]
    norms = np.linalg.norm(x, axis=1, keepdims=True)
    usable = norms[:, 0] > 0
    x = x[usable] / norms[usable]
    ids = ids[usable]
    n = x.shape[0]
    print(f"vectors={n} dim={dim} loaded in {time.time() - t0:.1f}s")

    off = ~np.eye(n, dtype=bool)
    sample = x[np.random.default_rng(0).choice(n, 4000, replace=False)]
    pair = sample @ sample.T
    iu = np.triu_indices(len(sample), 1)
    print(f"pairwise cosine over 4k sample: mean={pair[iu].mean():.3f} p50={np.median(pair[iu]):.3f} "
          f"p99={np.quantile(pair[iu], 0.99):.3f} max={pair[iu].max():.3f}")

    m = x.mean(axis=0)
    print(f"mean vector norm={np.linalg.norm(m):.3f}")
    c = x - m
    cov = (c.T @ c) / n
    eig, vec = np.linalg.eigh(cov)
    order = np.argsort(eig)[::-1]
    eig, vec = eig[order], vec[:, order]
    print("variance captured by top-k PCA dims (of centred data): " +
          ", ".join(f"k={k}:{eig[:k].sum() / eig.sum():.3f}" for k in DIMS))

    rng = np.random.default_rng(1)
    q_idx = rng.choice(n, QUERIES, replace=False)
    q = x[q_idx]
    qm = q @ m
    cq = q - m

    for k in DIMS:
        t1 = time.time()
        v = vec[:, :k]
        px = c @ v                      # n x k projected corpus
        rx = np.sqrt(np.maximum((c * c).sum(axis=1) - (px * px).sum(axis=1), 0.0))  # residual norms
        xm = x @ m
        pq = cq @ v
        rq = np.sqrt(np.maximum((cq * cq).sum(axis=1) - (pq * pq).sum(axis=1), 0.0))
        exact = q @ x.T                 # QUERIES x n
        print(f"\n=== k={k} (index memory per vector: {k + 2} floats vs {dim}; residual norm mean={rx.mean():.3f}) ===")
        for t in THRESHOLDS:
            ub = pq @ px.T + np.outer(rq, rx) + (qm[:, None] + xm[None, :] - float(m @ m))
            ub = ub + EPS
            hits = (exact > t)
            hits[np.arange(QUERIES), q_idx] = False
            cand = ub > t
            cand[np.arange(QUERIES), q_idx] = False
            missed = hits & ~cand
            hit_counts = hits.sum(axis=1)
            print(f"  threshold {t:.3f}: hits/query mean={hit_counts.mean():8.1f} median={np.median(hit_counts):7.0f} "
                  f"| candidates/query mean={cand.sum(axis=1).mean():9.0f} ({100 * cand.sum(axis=1).mean() / n:5.1f}% of corpus) "
                  f"| hits missed by bound={int(missed.sum())}")
        print(f"  (bound evaluation {time.time() - t1:.1f}s for {QUERIES} queries)")
    print(f"\ntotal {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main()
