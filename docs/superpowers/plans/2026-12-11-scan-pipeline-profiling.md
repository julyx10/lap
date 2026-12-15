# 扫描流水线诊断插桩与单点优化计划

> 日期：2026-12-11  
> 分支：lap/optimize-performance  
> 状态：诊断插桩已完成，等待机器空闲后进行私有沙箱 A/B；不改变并发参数，不直接进入扫描重构

## 当前进度（2026-12-11）

- [x] `ScanDiagnostics`、阶段计时和最终 `[scan-diag]` 聚合日志已接入 `t_utils.rs`。
- [x] thumbnail normal/heavy/global permit 等待已分开计时。
- [x] 诊断单元测试 4/4 通过。
- [x] Rust 全量测试此前已通过（416 passed / 7 ignored）；本轮修正后的针对性测试 4/4 通过。
- [x] `pnpm build` 和 `git diff --check` 已通过。
- [ ] 私有沙箱基线/插桩 A/B 尚未执行；当前机器存在持续高 CPU 进程，暂不启动长扫描。

## 一、方案

### 目标

先回答“扫描慢在什么阶段”，再根据私有沙箱中的 A/B 数据选择一个后续优化点。当前不以增加并发、重写扫描主循环或并行化去重为默认答案。

### 方案 A：聚合式诊断插桩

在 src-tauri/src/t_utils.rs 增加扫描级诊断状态，按一次 album scan 聚合记录：

- thumbnail：spawn、join、成功、失败数量；
- embedding：spawn、join、成功、失败数量；
- thumbnail normal/heavy permit 的累计等待时间；
- embedding permit 的累计等待时间；
- thumbnail/embedding 实际工作时间；
- traversal、thumbnail join、embedding drain 的阶段耗时；
- mark-and-sweep、Live Photo pairing、RAW+JPEG pairing、recount 耗时；
- processed、thumbnail joined、embedding joined 等账目对账结果。

只在扫描结束输出一条聚合日志，推荐格式：

    [scan-diag] album=... thumb_spawned=... thumb_joined=...
    embed_spawned=... embed_joined=... thumb_wait_s=...
    embed_wait_s=... thumb_work_s=... embed_work_s=...
    traversal_s=... thumb_join_s=... mark_sweep_s=...
    live_pair_s=... raw_pair_s=... recount_s=...
    accounting=ok|cancelled|mismatch

插桩必须保持以下行为不变：

- 不改变并发预算、队列结构和 permit 获取顺序；
- 不改变取消与 abort 语义；
- 不改变 index_finished、进度事件和 [scan-embeds] 协议；
- 不改变数据库事务边界和提交顺序；
- 不增加每文件日志。

### 方案 B：根据证据只选择一个单点修复

| 诊断结论 | 后续方向 | 备注 |
| --- | --- | --- |
| thumbnail permit 等待或 thumbnail join 占主导 | B1 thumbnail 调度/汇合优化 | 先单独验证 normal/heavy lane，不直接扩大总并发 |
| embedding drain 或 embedding permit 占主导 | B2 embedding 尾巴优化 | 保持相册先可用，单独降低 AI 尾部延迟 |
| heavy thumbnail 长时间独占 | B3 heavy lane A/B | 只对 heavy_budget=1 与 3 做受控对照 |
| ingest/metadata/DB/IPC 占主导 | B4 拆分 ingest 热点 | 先拆 metadata、DB、IPC 时间，不先改 JoinSet |
| cleanup、pairing 或 recount 占主导 | B5 cleanup 优化 | 分别处理 mark-sweep、pairing、recount |
| 主循环 traversal 与逐文件索引占主导 | B6 扫描重构 | 只有在数据确认串行主循环是瓶颈时才进入 2.6 |

### 方案 C：暂缓项目

以下项目在本轮不主动开工：

- 2.3 去重哈希并行化：先做独立 dedup 基准；
- SmartAlbumList 计数聚合；
- uiStore.fileVersions 长会话回收；
- settings listener 合并；
- album_id 反规范化；
- 未经诊断数据支持的并发参数调整。

## 二、执行计划

### 第 1 步：确认共享工作树和基线

只读确认，不暂存、不提交、不清理其他会话改动：

    git status --short --branch
    git diff --stat
    git diff --name-only
    git log -5 --oneline --decorate

重点确认当前仍为 lap/optimize-performance、HEAD 为当前协作会话已知版本，并记录现有未提交文件归属。不要处理 .openidea/、.zion-mcp/ 或 src-tauri/third_party/libjpeg-turbo。

### 第 2 步：确认私有沙箱

使用独立 identifier 和独立数据目录，例如 com.julyx10.lap.pre，只使用私有 bench 库。不得触碰共享 bench 库或生产库。

如果需要准备破坏性测试数据，必须使用 SQLite backup API；不得直接复制 WAL/SHM 文件。

每次实验记录：

- 冷启动/热启动状态；
- 样本文件数、总大小及图片/视频/RAW 分布；
- binary/profile 标识；
- RSS 峰值；
- metadata failure、database is locked；
- [scan]、[scan-embeds]、[scan-diag] 输出。

### 第 3 步：先写诊断状态的单元测试

建议在 src-tauri/src/t_utils.rs 的测试模块中覆盖：

1. 空诊断状态汇总为全零且 accounting=ok；
2. spawn/join 数量一致时对账通过；
3. join 少于 spawn 时报告 mismatch；
4. cancelled 场景不把被 abort 的任务误报为业务失败；
5. permit 等待与实际工作耗时分别累计，不发生重复计时。

实现 ScanDiagnostics 与 ScanStageTimes 后先运行针对性测试，再接入生产路径。

### 第 4 步：接入任务生命周期

在以下位置埋点：

- process_thumbnail_task：进入、normal/heavy permit 等待、全局 thumbnail permit 等待、实际 thumbnail 工作、完成/失败；
- process_embedding_task：embedding permit 等待、实际 embedding 工作、完成/失败；
- thumbnail_join_set.spawn 与 join_next：thumbnail spawn/join 对账；
- embedding_join_set.spawn 与 join_next：embedding spawn/join 对账。

计时应使用 Instant，诊断对象通过 Arc 共享；锁的临界区只做计数和累加，不做 I/O 或日志输出。

### 第 5 步：接入扫描阶段计时和最终日志

分别计时：

- traversal/indexing 主循环；
- thumbnail join；
- mark-and-sweep；
- Live Photo pairing；
- RAW+JPEG pairing；
- recount；
- embedding drain。

最终日志只输出聚合结果。扫描取消、遍历失败或任务 mismatch 时仍输出诊断，但明确标记 cancelled 或 mismatch，不能用失败路径的零值掩盖问题。

### 第 6 步：验证插桩版本

先做静态和单元验证，再做完整构建验证：

    cargo test --release --manifest-path src-tauri/Cargo.toml -- --test-threads=1
    cd src-vite && pnpm build

不打包、不安装、不提交。若共享工作树已有与本任务无关的前端或 Rust 改动，按现有基线解释结果，不覆盖或回滚它们。

### 第 7 步：私有沙箱 A/B

在相同数据、相同 binary/profile、相同机器状态下：

- 基线版本至少运行 3 次；
- 插桩版本至少运行 3 次；
- 冷/热状态分开记录；
- 失败运行单独标记，不混入中位数；
- 保留完整日志和汇总表。

首轮只比较测量本身是否改变端到端行为，不改变调度参数。若插桩导致明显回归，先缩减锁争用或改为局部计数，再进行诊断。

### 第 8 步：选择唯一后续方向

按以下顺序决策：

1. 若出现 accounting mismatch、取消账目错误或数据一致性问题，先修正确性，不做性能优化；
2. 否则选总耗时贡献最大的单一阶段；
3. 若两个阶段接近，选择风险更低、可独立 A/B 的阶段；
4. 只创建一个后续优化任务，完成该任务的前后 A/B 后再决定下一项。

后续优化必须有明确的前置假设、改动范围、回滚条件和验收指标，不允许“顺手”扩大到其他候选项。

### 第 9 步：回写跟踪文档

将诊断结果、A/B 数据、选择理由和未选择项追加到 .qoder/specs/rust-perf-audit.md，至少包含：

- 实验日期和 binary/profile；
- 样本库规模与文件类型分布；
- 每次运行的墙钟、RSS、错误数；
- 各阶段中位数及离散情况；
- accounting 结果；
- 选择的唯一后续方向；
- 未选择方向及原因；
- 是否需要下一轮真实扫描。

## 三、验收标准

### 插桩验收

- Rust 全量测试无新增失败；
- 前端构建通过；
- 现有 [scan]、[scan-embeds] 和事件协议保持兼容；
- 诊断日志能覆盖成功、取消、遍历失败和任务异常路径；
- 诊断计数与 JoinSet 实际生命周期一致；
- 插桩版本在私有沙箱中没有可观测的功能回归或明显性能回归。

### 后续优化验收

- 只修改一个已被数据确认的瓶颈方向；
- 前后 A/B 使用同一数据和相同运行口径；
- 以中位数而不是单次最好成绩判定；
- 同时检查墙钟、RSS、锁错误、metadata failure 和扫描账目；
- 若收益不足或风险超出预期，保留诊断插桩并回滚该单点改动。

## 四、停止条件

出现以下任一情况时暂停继续优化并报告：

- 共享工作树出现无法判定归属的冲突改动；
- 私有 identifier 未能与生产库隔离；
- 诊断计数与进度/JoinSet 账目不一致；
- A/B 样本或运行状态不可控；
- 需要修改并发参数、事务语义或事件协议才能继续，而该修改尚未单独评审。

