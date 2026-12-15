# 分组 HNSW 实验

这是独立合成实验，不参与应用构建。按每个 f32 的完整位模式和向量长度分组，哈希碰撞时比较完整向量；结果将节点展开为文件 ID。正负零视为不同值，NaN 只有位模式完全相同时才属于同组。强制碰撞测试包含这些边界。

```sh
cargo test --release --manifest-path docs/superpowers/experiments/grouped-ann/Cargo.toml
cargo run --release --manifest-path docs/superpowers/experiments/grouped-ann/Cargo.toml -- 4096 pairs
```

模式为 `same`、`pairs`、`unique`。成对重复和不重复场景使用独立种子生成 40 个查询，并断言查询向量不在语料中；全部相同场景使用语料向量作查询，只验证展开效果。`candidate_expand_ms` 包含图查询和 ID 展开，不包含最终阈值评分；`exact_scan_avg_ms` 为独立精确扫描，二者的工作内容不同。数据均为 128 维合成向量，结果用于定位问题而非生产性能结论。分组增删改原型在变更后将图标记为无效，测试将精确分组结果与逐条评分对照；它不参与生产。图构建包含随机因素，应用的阈值搜索必须返回所有命中，不能由有限测试的召回来保证。
