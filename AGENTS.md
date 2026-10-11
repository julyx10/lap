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
- `faces(id, file_id, bbox, embedding, person_id, created_at)`
  - 外键：`file_id → afiles ON DELETE CASCADE`，`person_id → persons ON DELETE SET NULL`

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

## 6. 本次改动记录（2026-10-11）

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

## 7. 待优化 / 已知问题

- **[重要] 重新索引会覆盖手动合并/拆分。** `reset_faces` 会把 `faces.person_id` 清空后重聚类，
  人工修正会被冲掉。若要保留，需要新增一列「手动指定」标记，聚类时对已标记的 face 跳过重算
  —— 属于需要先确认的设计决策，**尚未实现**。
- **人物拆分的入口还比较薄。** 目前只有图片查看器人脸框上的「不是此人」（每次拆 1 张脸）。
  缺少「在人物详情里多选若干张脸 → 批量拆出并命名」的界面。
  `splitPerson(personId, faceIds, name)` 后端已支持多选与命名，只差 UI。
- **`delete_person` 的确认框文案**未补 i18n（沿用硬编码/默认文案），需要时补 15 个语言文件。
- `fix/delete-person-orphan-faces` 分支尚未合并回 `main`。
- **PowerShell 注意**：`$ErrorActionPreference='Stop'` 时原生程序写 stderr 会抛 `NativeCommandError`
  （`dev-build.ps1` 用 `Invoke-Tool` 包裹规避）；确认中文文件内容请用 Python 按 UTF-8 读取，
  并设 `$env:PYTHONIOENCODING='utf-8'`。
