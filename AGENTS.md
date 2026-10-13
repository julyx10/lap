# AGENTS.md

面向在本仓库（**Lap** — 本地优先的开源照片管理器）里协作的 AI Agent / 开发者的速查指南。
改动前请先读「代码约定」与「本机原生依赖的坑」两节。

---

## 1. 项目简介

- 桌面照片管理 / 相册应用，带本地 AI 搜索与人脸识别、人物聚类。
- 技术栈：
  - 外壳：**Tauri 2**（Rust，edition 2024，release 用 `opt-level="z"` + LTO）
  - 前端：**Vue 3 + Vite + Pinia + vue-router + Tailwind 4/daisyUI + vue-i18n**（`src-vite/`）
  - 数据层：**SQLite**（捆绑的 `rusqlite`，`PRAGMA foreign_keys = ON`）

## 2. 目录结构

| 路径 | 说明 |
| :-- | :-- |
| `src-tauri/src/` | Rust 后端，按 `t_*.rs` 模块拆分（约 40 个文件） |
| `src-tauri/src/t_sqlite.rs` | 核心数据层（很大，~400KB），表结构 + 所有 DB 操作 |
| `src-tauri/src/t_cmds.rs` | IPC 命令聚合层 |
| `src-tauri/src/main.rs` | 注册 IPC 命令（新增命令必须在这里登记） |
| `src-tauri/src/t_face.rs`, `t_cluster.rs` … | 人脸 / 聚类等子模块 |
| `src-vite/src/components/` | Vue 组件 |
| `src-vite/src/common/api.js` | 前端对所有 IPC 命令的封装 |
| `src-vite/src/locales/*.json` | 15 个语言文件（见 §5.1） |
| `src-vite/src/assets/icons/*.svg` | 图标，经 `src-vite/src/common/icons.js` 再导出 |
| `功能优化/` | 中文的需求 / 可行性分析文档 |
| `dev-build.ps1` | 本仓库的一键构建 / 运行 / 测试脚本（见 §3） |

**数据模型（人物相关）**

- `persons(id, name, cover_face_id, thumbnail, created_at)`
- `faces(id, file_id, bbox, embedding, person_id, locked, created_at)`
  - 外键：`file_id → afiles ON DELETE CASCADE`，`person_id → persons ON DELETE SET NULL`
  - `locked = 1` 表示「这张脸的归属由用户固定」：重新聚类不得改动它（见 §7）

## 3. 构建 / 运行 / 测试

统一走仓库内脚本 `dev-build.ps1`（Windows / PowerShell）：

```powershell
.\dev-build.ps1 -Task build            # 前端 + Rust（debug）
.\dev-build.ps1 -Task build -Release   # release
.\dev-build.ps1 -Task run              # 构建后启动 app
.\dev-build.ps1 -Task test             # cargo test（可加 -Filter <name>）
.\dev-build.ps1 -Task test -Filter person_merge_split_tests
.\dev-build.ps1 -Task clean
```

- 产物：`src-tauri\target\debug\Lap.exe`（约 84MB）。典型耗时：前端 ~1–2s，Rust ~60s。
- 只改前端时可直接：`cd src-vite; npx vite build`。

### 🔧 构建卫生规则（必须遵守）

> **每次重新构建成功后，必须主动清理上一次构建产生的文件，不要让它们越积越多。**

这条规则已固化进 `dev-build.ps1`：每次 `build` / `run` / `bootstrap` 成功后会自动执行
`Clear-BuildResidue`，清理：

1. `%TEMP%\ortwheel`（ORT 引导下载 + 解压的临时目录，动辄上百 MB）、`%TEMP%\ortwheel*.zip`、`%TEMP%\nasm-*.zip`；
2. 仓库内构建 / 运行产生的零散文件：仓库根、`src-tauri/`、`src-vite/` 下的 `*.lnk`、`*.tmp`、`*.log`。

**刻意不清理** `target/` 与 `dist/`：前者是增量编译必需（清掉会导致全量重编），
后者 Vite 每次构建都会 `emptyOutDir` 重写。

- 需要跳过清理时加 `-KeepResidue`。
- **手工清理时也要遵循同一原则**：构建完顺手删掉上次留下的临时 / 零散产物，别放任堆积。
- 构建若报 `failed to remove file ... os error 5`，通常是还有 `Lap.exe` 在运行占用了输出文件。
  脚本会提前给出明确提示；加 `-StopRunning` 可自动关掉再构建。

### ⚠️ 本机原生依赖的坑（手工调用 cargo 时必读）

`build.rs` 会用 CMake 编译 **LibRaw / libjpeg-turbo / libheif / libde265**，并链接 **ONNX Runtime**。
脚本已处理下面三点，**手工跑 `cargo` 前务必先设置好环境**，否则会构建/链接失败：

1. **cmake 必须 < 4.0**（第三方 `cmake_minimum_required` 太旧）。脚本固定 `cmake==3.31.6`（pip）。
2. **nasm** 供 libjpeg-turbo 的 SIMD 使用（脚本安装便携版 2.16.03）。
3. **ONNX Runtime**（`ort = "=2.0.0-rc.10"`）需要导入库。直接 `cargo test` 会报
   `__std_search_2` 之类未解析符号 —— 必须先设
   `ORT_LIB_LOCATION=%LOCALAPPDATA%\lap-build-tools\ort-dym`
   （该目录由脚本用官方 ORT 1.22.0 DirectML DLL → `.def` → `lib.exe` 合成 `onnxruntime.lib`）。

## 4. 提交 / 版本管理约定

- 用户使用中文沟通；提交信息请用**中文**，格式 `type(scope): 标题`。
- **不要用 heredoc 写提交信息**（PowerShell 不支持）。做法：
  先写一个 UTF-8 的 `.git/COMMITMSG.txt`，再 `git commit -F .git\COMMITMSG.txt`，最后删除。
- 源码在磁盘上是 **LF**（`.gitattributes: * text=auto eol=lf`）。
- 本地生成的 `*.lnk` 已在 `.gitignore` 中忽略。

## 5. 代码约定

### 5.1 国际化（i18n）

- 语言文件：`src-vite/src/locales/{en,zh-CN,zh-TW,ja,ko,de,fr,es,it,nl,pl,pt,ru,uk,hu}.json`。
- **新增 / 修改文案必须同步全部 15 个语言文件。**
- 改动方式：用 Python 做**文本插入**（插到锚点行前），**不要** `json.loads` → 改 → `json.dump`，
  否则整文件重排、diff 爆炸。改完用 `json.loads` 校验，并确认没有重复的顶层键。

### 5.2 图标

- 新增 `.svg` 放到 `src-vite/src/assets/icons/`，再在 `src-vite/src/common/icons.js` 里
  `export { default as IconXxx } from '...'`。

### 5.3 跨组件通信

- 组件间通知沿用 **window 事件**风格（参考 `src-vite/src/common/previewWindow.ts`）。
  人物相关变更用 `src-vite/src/common/personEvents.ts` 的 `notifyPersonsChanged()` / `PERSONS_CHANGED`。

### 5.4 SQLite（重要）

- **同一条 SQL 里不要混用裸 `?` 与显式 `?N`。** SQLite 给裸 `?` 分配的是「已见最高索引 + 1」，
  而不是顺序位置，参数会悄悄绑到错误的列上（曾导致 "Wrong number of parameters" / 断言失败）。
- 统一用 `t_sqlite.rs` 里的 `numbered_placeholders(n)` 生成 `?1, ?2, ...`。
- 事务用 `conn.unchecked_transaction()` + `tx.commit()`；需要解磁盘图片（如生成缩略图）的动作放在提交之后，
  并允许失败（`unwrap_or`）。

### 5.5 前端

- 组件使用 `<script setup>`（TypeScript），保持小而可组合，沿用现有 Tailwind / daisyUI 写法。
- 所有 IPC 调用都经 `src-vite/src/common/api.js` 封装，不要在组件里直接 `invoke`。

## 6. 改动记录（2026-10-11）

主题：**人物合并 / 拆分**（依据 `功能优化/人物合并与拆分-改动分析.md`），
分支 `fix/delete-person-orphan-faces`。

| commit | 内容 |
| :-- | :-- |
| `5583c03` | fix：删除人物时不再遗留不可见的「孤儿人脸」 |
| `2d55b79` | chore：新增 `dev-build.ps1` 一键构建脚本 |
| `0a5002f` | **Step 1 后端**：`Face::move_to_person`、`Person::merge_into/split/best_face_on/owners_of_faces_on/refresh_thumbnail_on/exists_on`；`PersonMergeResult` / `PersonSplitResult`；新增 IPC `merge_persons` / `split_person` / `move_faces_to_person` 并在 `main.rs` 注册；新增 11 个 `person_merge_split_tests`；**修复 SQLite 占位符混用 bug（顺带）**；`dev-build.ps1` 增加 `-Task test` |
| `2ffe807` | **Step 2 前端「合并到…」**：新增 `MergePersonDialog.vue`（可搜索、滚动分页、排除来源人物）；`Person.vue` 更多菜单接入并在合并后选中目标人物；新增 `IconMerge`；15 语言补 `person.merge.*`、`menu.person.merge` |
| `2aba85a` | **Step 3 前端「不是此人」拆分**：`Image.vue` 人脸框 hover 显示拆分按钮（反向缩放保持屏幕尺寸），调用 `splitPerson` 把单张脸拆到新人物；新增 `common/personEvents.ts`；`Person.vue` 监听刷新；15 语言补 `person.split.*` |

验证：`cargo test person_merge_split_tests`（11 通过）、`npx vite build`、`.\dev-build.ps1 -Task build` 均通过。
（构建剩余两条 warning 为既有问题：`t_cmds.rs` 的 `app_handle` 仅在 macOS 使用；MSVC `LNK4098`。）

后续维护：`dev-build.ps1` 增加了构建后自动清理（`Clear-BuildResidue`，见 §3 的构建卫生规则）
与 `-StopRunning`（避免运行中的 `Lap.exe` 占用输出文件导致 `os error 5`）。

## 7. 改动记录（2026-10-12）

主题：**界面文案清理 + 人物锁定（把「索引」与「重新聚类」拆开）+ 人脸的单张 / 批量操作入口**，
分支 `fix/delete-person-orphan-faces`。

| 内容 | 说明 |
| :-- | :-- |
| 人物菜单文案 | 根因是键名对不上：`Person.vue` 读 `person.merge.menu`，实际键是 `menu.person.merge`；`menu.person.rename` / `menu.person.delete` 在 15 个语言文件里根本不存在，只能落到硬编码英文兜底。现已改用正确键并补齐 15 语言文案 |
| 其他英文显示 | 窗口标题（设置 / 图像查看器 / 拼图 / 图像编辑器）改用已有 i18n 键；相册编辑与导入整理的「选择文件夹」原生弹窗补上本地化标题 |
| 自动名本地化 | 聚类新建的人物名固定存 `Person N`（`t_common::AUTO_PERSON_NAME_PREFIX`），默认图库名存 `Default Library`；新增 `common/displayNames.ts` 在**显示层**按当前语言翻译（重命名时把译文回写为规范形式），老库无需迁移 |
| 人物锁定 | `faces` 新增 `locked` 列（幂等 `ALTER TABLE`，老库默认 0）。人物菜单里「锁定/解锁人物」作用于该人物全部人脸；列表行显示锁图标（全锁 / 部分锁）；批量与单张脸的入口见下一行 |
| 批量拆分 / 锁定 | 图片查看器人脸框上的「不是此人」「锁定」两个悬浮按钮**移到多选模式右侧面板的「整理」区**（`SelectionPanel.vue` + `Content.vue`）：人物视图的网格本就按人物筛选，所以多选即「这个人的这些照片」，一次可拆分或锁定/解锁选中照片里该人物的全部人脸。新增 IPC `get_person_faces_in_files`（一次查询拿回选择范围内该人物的人脸 id / 锁定状态，不带 bbox 与 embedding） |
| 索引结束后内容区空白 | `Content.vue` 的 `face_index_progress` 监听会在索引进度事件里清空内容区，而结束事件从来不重新加载：旧实现靠「重聚类会重建全部人物 id」侥幸触发内容刷新，改成增量索引 + 锁定制之后 id 常常不变，网格就一直空着（列表里却高亮着人物）。现在 `face_index_finished` 在人物视图下重新加载内容；同一处修复了内容区标题显示 `Person 7` 而非「人物 7」的问题 |
| 单张照片的人脸入口 | 回到**文件右键菜单**（`common/fileMenu.ts`）：人物视图里右键一张照片时多出「不是此人」「锁定此脸 / 解锁此脸」，以及「设为 ›」里的「设为人物封面」。菜单需要先知道这张照片里有没有该人物的人脸、是否已锁定，所以新增 `common/personFaces.ts` 保存这份上下文（`refreshContextFileFaces`），`Thumbnail.vue` / `MediaViewer.vue` 在**弹出菜单前**先刷新它，菜单项据此显隐与改文案。动作逻辑集中在 `runPersonFaceMenuAction`，网格（Content.vue）与图片查看器（ImageViewer.vue，跨窗口用 `message-from-image-viewer: persons-changed` 回到主窗口）共用 |
| 设为人物封面 | 新增 `Person::set_cover_from_file` + IPC `set_person_cover_from_file`：取该人物在这张照片里**最大的那张脸**作为封面（与自动封面的规则一致），没有该人物的人脸则报错而不是沿用旧封面 |
| 合并支持多来源 | `MergePersonDialog` 不再有 props（与入口人物无关），**全部人物**都列出来：**点行 = 勾选/反选**，勾选的人一起参与合并；其中**一个是目标**（存活者），**其余勾选的人并入它、随后被删除**。**第一个勾选的为默认目标**（目标被取消勾选时会自动落回当前第一个勾选的），也可以在**行尾**用「设为目标」把目标换成任意一个已勾选的人（目标行显示「目标」徽标）。勾选不足 2 个或没有目标时「合并」禁用。`merge_persons` 本来就接受多个来源，一次提交可合并任意多个。`person.merge.hint` / `hint_many` 按勾选数量说明，新增 `person.merge.target` 与 `person.merge.set_target` |
| 合并对话框居中 | 去掉 `position-key`：`ModalDialog` 只在给了 key 时才把位置记进 localStorage，不给就每次居中（见 `ModalDialog.vue` 的注释） |
| 合并列表改 2 列 | 选区改成 `grid grid-cols-2`（按行填充，滚动分页逻辑不变），行内头像 50 → 64px（挑选合并对象主要靠认脸），列表高度 `min-h-64` / `max-h-[62vh]`（跟着窗口），对话框宽度 `Math.min(820, max(480, innerWidth - 80))`——两列 64px 头像需要 ~800px，而 `ModalDialog` 只夹位置、不夹宽度，所以在窄窗口自己收窄。占位（加载中 / 未找到）放在网格外，整行显示 |
| 合并后的内容区（再次） | 目标人物可能与当前正在浏览的是同一个人，此时 `libConfig.person.id` 不变，内容区（按人物筛选的文件列表）不会自己刷新（侧栏计数已更新、网格还是旧的）。现在 `Person.vue` 在合并后比较前后 id：**id 没变时**派发 `person-content-changed`（`common/personEvents.ts`），`Content.vue` 在人物视图下重新加载；id 变了则交给既有的 `libConfig.person.id` 监听，避免重复加载 |
| 修既有失败测试 | `checkpoint_db` 不再用 `try_exists`（Rust ≥ 1.98 对「路径中间是普通文件」返回 `Ok(false)`，会把无法检查的库当成「不存在 → 不用处理」），改用 `symlink_metadata`：NotFound 才是「没有这个库」，其余错误照样往上抛。测试里的断言改为用「目录当数据库」这种跨平台可靠的情形，另一条（父路径是文件）只在 Unix 上断言，因为 Windows 报的是 `ERROR_PATH_NOT_FOUND`，与「文件不存在」无法区分 |
| 索引与重聚类拆分 | `cluster_faces` 拆为 `assign_new_faces`（**索引人脸** = 只检测新照片、只给新脸找归属，已有归属一律不碰）与 `recluster_unlocked`（**重新聚类** = 只重排未锁定的脸，锁定人脸作为锚点）。共用 `run_clustering`，结果由 `Face::apply_clustering_on` 在**单个事务**里写回：取消或出错不再破坏数据（旧实现会先清空全部人物与人脸归属，取消即丢失） |
| 顺带清理 | 删除不再使用的 `Face::reset_all_assignments` / `assign_to_person` / `Person::update_all_thumbnails`；`Person` 分页返回 `face_count` / `locked_faces`，`Face` 返回 `locked`；新增 IPC `set_person_locked` / `set_faces_locked` / `recluster_faces`；15 语言去掉随悬浮按钮一起消失的 `person.lock.face_*`，改为 `person.batch.*` |

验证：`cargo test`（**107 项全部通过**：新增 `t_cluster::clustering_tests` 7 项、`person_merge_split_tests` 新增 6 项）、
`npx vite build`、`.\dev-build.ps1 -Task build` 均通过。

## 8. 改动记录（2026-10-14）

主题：**把本地历史接到上游血缘上，并合并官方 v0.3.3**（官方 2026-10-12 发布；相对 v0.3.2
共 88 个提交 / 199 个文件，其中 78 个提交本来就在这份代码里）。

| 内容 | 说明 |
| :-- | :-- |
| 基线认定 | 本地快照（`70ab823`）的**内容**其实是上游 `214e66b`（2026-10-09，`fix: align multi-select panel controls and exit animation (#407)`）的树，只有三处版本号还写着 0.3.2 —— 上游要到发布提交 `f3e3de7` 才改版本号。依据：4 个未被本地改动的文件的 blob 哈希反查命中该提交、目录 mtime 与之相同、且 `git diff 214e66b <快照>` 只剩 11 个文件的本地化差异（新增 `.gitattributes`；改 `.gitignore` 与两个 `scripts/download_*.sh`；删除 `third_party` 子模块目录与 `src-vite/.vscode`；新增 `功能优化/` 两份自研文档） |
| 历史重建 | 快照是孤根提交，直接合并没有共同祖先，会把 199 个文件全判成冲突。做法：用 `commit-tree` 造出「本地基线」提交 `D`（父 = `214e66b`，树 = 快照树），再 `git rebase --onto D 70ab823` 重放 17 个本地提交。重基后尖端树哈希与 `c392579` 完全相同（`e1f8bb2e…`），本地改动零丢失 |
| 合并 v0.3.3 | 合并提交 `3e46206`：65 个文件、+1561/−839，即上游 `214e66b..f3e3de7` 的 10 个提交。冲突只有 3 处，且都在 import 行，按并集解决：`Content.vue`（上游加 `refreshFileInfo` ↔ 本地加 `listenFaceIndexFinished`）、`Image.vue`（上游加 `IconBrightnessUp`/`IconEmbedded` ↔ 本地加 `personEvents`）、`Person.vue`（上游把 `PERSON_PAGE_SIZE` 挪进 `constants.ts` ↔ 本地加 `setPersonLocked`/`reclusterFaces`）。15 个语言文件全部自动合并 |
| 分支整理 | `main` 已重指到上游发布点 `f3e3de7`（与上游逐字节一致），成为干净的上游点，且已是 fix 分支的祖先——一条 `git merge --ff-only` 就能合回主线。`backup/pre-v033` 指向重基前的旧尖端 `c392579`，可随时退回 |
| 验证 | 工作树内 `npx vite build` 与完整 `cargo build` 通过（只剩 §6 记录的那两条既有 warning），人工试用确认功能正常；主工作区 `.\dev-build.ps1 -Task build` 通过（4m44s） |
| 新检出 / 新工作树的坑 | ① `src-tauri/third_party` 的 4 个子模块不会自动就位（`git submodule update --init`，或指向已有源码）；② `src-tauri/resources/`（模型 + ffmpeg，已被 gitignore）缺失时，`tauri.conf.json` 里 `resources/models/*`、`resources/ffmpeg/*` 两个 glob 匹配不到任何文件，而 tauri-utils 对此返回的是**硬错误** `GlobPathNotFound`：tauri-build 打印一行（走 stdout，混在 CMake 日志里几乎看不见）后 `exit(1)`。构建前先把 resources 补齐即可 |

## 9. 待优化 / 已知问题

- **「索引人脸」现在是纯增量**：已有归属不会被重排，改聚类阈值只影响后续新脸匹配，要重排得走「重新聚类」。
- **批量拆分不会顺手命名**：新人物沿用 `split_person` 的默认行为（无名字 → 显示「未命名人物」）。
  `splitPerson(personId, faceIds, name)` 后端已支持命名，需要时可在面板上加一个命名输入框。
- **人脸级操作只在多选面板**：图片查看器里单张脸的「拆出 / 锁定」按钮已移除；要处理单张照片，
  在网格里选中它（一张也能选）后用面板操作即可。若之后想恢复查看器内的单脸入口，可从 git 历史取回。
- **macOS 原生菜单栏**（`t_menu.rs`，仅 macOS 生效）仍是英文，需要在启动时把语言设置传给 Rust。
- **DedupPane 的两个 `aria-label`** 是英文（仅屏幕阅读器可见），以及 macOS 文件选择器的过滤器名 `Applications`。
- **数据级默认名**只做了显示层本地化：数据库里仍是 `Person N` / `Default Library`。
- ~~**`delete_person` 的确认框文案**未补 i18n~~：2026-10-14 核对，`msgbox.delete_person.{title,content,ok}`
  在 15 个语言文件里都已存在，`Person.vue` 也确实走 i18n —— 该条不成立。
- **上游 v0.3.3 对这些也没有改**（2026-10-14 逐条核对 v0.3.3 源码）：DedupPane 的两个 `aria-label`、
  macOS 文件选择器的 `Applications` 过滤器名、macOS 原生菜单栏英文。
- 本地改动仍只在 `fix/delete-person-orphan-faces` 上：`main` 现在是干净的上游 v0.3.3 点，
  要合回主线就 `git checkout main && git merge --ff-only fix/delete-person-orphan-faces`。
- **PowerShell 注意**：`$ErrorActionPreference='Stop'` 时原生程序写 stderr 会抛 `NativeCommandError`
  （`dev-build.ps1` 用 `Invoke-Tool` 包裹规避）；确认中文文件内容请用 Python 按 UTF-8 读取，
  并设 `$env:PYTHONIOENCODING='utf-8'`。
