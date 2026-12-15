# Lap patch to hnsw_rs 0.3.4

The reverse-neighborhood update in `src/hnsw.rs` indexes the neighbor list by
the layer currently being updated, rather than by the new point's highest
layer. With the upstream code, full-width searches of concurrently built
graphs can miss points with no incoming layer-zero edge.

This change does not solve graph degeneration for many identical vectors.
Lap keeps approximate search disabled until that issue and candidate limits
have been addressed and validated. The original MIT and Apache licenses are
included in this directory.
