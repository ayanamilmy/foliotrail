# 原生 Git 验收记录（硬目标 A）

状态图例沿用 `TODO` / `PART` / `GREEN` / `GAP/未验`。本文件只记录已实测的部分，不把“能读”说成“能安全写入”。

## G0 — 纯 Rust 只读 Git 读取器（2026-12-18，PART）

新增工作区 crate `core-git`，目标是已有 Git 仓库的只读检查：不启动 `git.exe`、不运行 hooks/filter、不写 `.git/index`、refs、objects 或工作树，也不把 FolioTrail 自有历史库放进仓库。普通非 Git 文件夹继续只走 `core-history`，此 crate 不参与其写入路径。

### `gix` 评估（如实记录）

- 当前环境 `cargo search gix` 无法连接 crates.io（代理 127.0.0.1，连接超时）；本机 Cargo registry `src/cache` 中也没有 `gix` / `git2` / `libgit2-sys` 包，因此本轮无法下载、固定或构建 `gix`。
- 没有使用系统 `git.exe` 充当应用后端，也没有改网络配置。先采用最小纯 Rust 读取器；`flate2` 是已有工作区离线依赖，新增 SHA-1 为固定小实现，无 `unsafe`、无新外部进程依赖。
- 下一步在有可审计的离线包/可访问 registry 后再评估 pin `gix`；当前自研读取器继续保留为安全/对照层或按评估替换。此缺口不隐藏。

### 已实现并可运行

- `Repository::discover(path)`：从文件夹或文件向上发现 `.git` 目录/`.git` 文件（`gitdir:` 指针），识别 bare 仓库（可读 HEAD/graph，`status` 明确 `Unsupported`）。`commondir` 支持链接工作树布局的基本对象目录。
- refs/HEAD：loose refs、`packed-refs`、symbolic ref 链、detached HEAD、未出生分支（无提交）、annotated tag 到 commit 的 peel；枚举 `refs/heads/*` 与 `refs/tags/*`。
- 对象库：loose object（zlib 解压 + SHA-1 完整性校验）、pack index v2、pack 非 delta 对象、OFS_DELTA/REF_DELTA（递归 base、delta 拷贝/插入指令）；解析 tree 条目与 commit 头（tree、多 parent、author/committer、时区后的 Unix 时间毫秒、summary/message）。每对象类型/大小有边界检查，delta 深度上限 64。
- index：读取 `.git/index` v2/v3 条目（mode/oid/flags/stage，冲突 stage 收集；未知必需扩展/版本给出错误而不写）。缺失 index 按空 index 处理。
- 工作区状态：HEAD tree 对 index 的 staged 增/改/删；index 对工作树文件内容（Git blob SHA-1，符号链接目标文本）与基本 mode 的 unstaged 改动/删除；只读遍历列出 untracked；conflicted 路径单列。
- 历史图与差异：`graph(limit)` 从 HEAD 沿全部 parent 按提交时间取图（含 merge 双父），`diff_commits(from,to)` 展开 tree 比较增/改/删。只读 API，不提供 stage/commit/checkout/merge 写入。
- 测试用系统 `git` 只在 `tempfile::TempDir` 的隔离目录构建 oracle；强制 `GIT_CONFIG_NOSYSTEM=1`、临时 `GIT_CONFIG_GLOBAL`/`HOME` 与显式 author/committer；不触碰个人仓库。不存在应用调用 `git.exe` 的代码路径（`core-git` 库不包含 `Command`）。

### 已保存验证

- `cargo test -p core-git -- --test-threads=1`：**6 passed / 0 failed** → `docs/acceptance/evidence/git-reader-tests.txt`。
  - SHA-1 标准向量与分块流式一致；
  - tree/commit 解析与 delta 指令单元测试；
  - 隔离临时仓库：HEAD、单提交 graph、refs；
  - staged（含 staged 后再改）、unstaged 改/删、untracked、index_version、conflicted 空；
  - **读取前后 `.git/index` 与 `.git/HEAD` 字节完全不变**（只读证明）；
  - `git gc --aggressive --prune=now` 后读取 packed delta、含双父 merge 的 graph、`diff_commits` 两个 commit 的增/改；
  - 非仓库返回 `NotRepository`，bare 仓库 `status` 返回 `Unsupported`、graph 为空且不崩溃。
- 全工作区 `cargo test --workspace`：**115 passed / 0 failed / 2 ignored** → `docs/acceptance/evidence/git-foundation-workspace-tests.txt`。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过 → `docs/acceptance/evidence/git-reader-clippy.txt`。
- `cargo fmt --all -- --check`：通过（本轮执行）。

## G1 — 显式暂存/取消暂存/提交（2026-12-18，PART）

- 新增纯 Rust 写入 API：`Repository::stage_paths(&[path])`（修改/新增/删除暂存）、`unstage_paths(&[path])`（按 HEAD 重置 index，不动工作树）、`commit(message, &GitIdentity)`（用当前 index 构树写 commit 对象并以 ref 锁更新符号 HEAD 分支）。
- 安全约束：写入前要求 `index.lock` 不存在且可 `create_new`；持有锁后重新读取 index，遇到 v3/v4、非 UTF-8 index 路径、必需扩展（小写签名）、冲突 stage、assume-valid/skip-worktree 等特殊 flags 时**拒绝写入**。暂存只接受明确文件路径，不支持目录递归；删除文件仅在 index 已有该路径时成功。写 index 用同目录 `index.lock` → 写全量并 `sync_all` → 原子 rename；异常路径 Drop 清除**自己创建的**锁，不触碰外来锁。
- Index 写出为 v2：清空 stat cache（零值，Git 会以内容重校而不盲信 mtime），stage 0，flags 只含 name length；条目按路径排序并补 8 字节对齐，尾部 SHA-1 重新计算；丢弃可选缓存扩展（如 TREE）而不丢必需扩展（遇到必需扩展直接拒绝）。该简化仅用于显式写入；无 UI，预览/自动保护点/回退流程尚未接入。
- 提交：拒绝空 message/非法身份、merge/cherry-pick/revert/bisect 进行中、detached HEAD、冲突 index、与 HEAD tree 相同的空提交。按 Git tree 排序规则递归写 tree（40000/100644/100755/120000/160000 模式校验）与 commit（tree、单 parent、author/committer、UTC 时间戳），对象用 zlib 临时文件 + rename 写入并在引用前回读验证；分支 ref 用 `<ref>.lock`、写前重查旧 HEAD oid、原子替换；不写 index/工作树、不运行 hooks/filter/外部 git。
- 测试（`docs/acceptance/evidence/git-writer-tests.txt`，**8 passed**；前 6 项为 G0）：
  - `stage_paths` 暂存修改/新增/删除后，`git diff --cached --name-status --no-renames` 与预期完全一致；HEAD 文件未变；reader status 无 unstaged/untracked；
  - `unstage_paths` 只移除 `added.txt` 的暂存并恢复 untracked，再次暂存后 `commit` 生成新提交；`git rev-parse HEAD == outcome.commit`、parent == 旧 HEAD、summary 正确，`git fsck --strict` 通过，HEAD 仍 symbolic，分支 ref 指向新提交，工作树保持；
  - 写入失败：外来 `index.lock` 保留原字节且不删除；`../` 路径与目录暂存被拒绝并清理自己的锁，index 字节不变；无变化提交被拒绝且 ref 不变；外来 `main.lock` 保留且 ref 不变，移除后可成功提交。
- 全工作区 `cargo test --workspace`：**119 passed / 0 failed / 2 ignored**（`git-writer-workspace-tests.txt`）；严格 clippy 通过（`git-writer-clippy.txt`）。

## G1b — 只写 ref 的分支创建（2026-12-18，PART）

- 新增 `Repository::create_branch(name, start_oid)`：校验 Git 分支名（拒绝空/空白、控制字符、`..`、`@{`、`\\`、前导 `-`、组件以 `.` 开头/`.lock` 结尾、尾随 `/` 或 `.` 等）；`start_oid` 必须 peel 到有效 commit；已存在/并发同名拒绝；只写 `common_dir/refs/heads/<name>` 的 `<ref>.lock` → 原子 rename，**不切换 HEAD、不改 index、不写工作树**。没有分支删除/重命名/切换 API。
- 新增测试：临时 Git 仓库两次 commit 后创建 `feature/native-reader` 指向第一个 commit；`git rev-parse` 与 outcome 一致，HEAD 仍 `main`，index/HEAD 字节与工作树文件不变；重复名和非法分支名拒绝；外来 `ref.lock` 保留且不产生 ref，移除后可创建。`core-git` 测试 **9 passed**（`git-writer-tests.txt`），全工作区 **122 passed / 0 failed / 2 ignored**。
- 未验/缺口：无 UI/影响预览/自动保护点；分支切换、删除、重命名、安全合并不存在。

## G1c — 仅干净工作树的分支切换（2026-12-18，PART）

- 新增 `Repository::switch_branch(name)`：只允许本地符号 HEAD 分支、目标分支已存在、**工作树与 index 完全干净且无 untracked/conflict**。目标树的 symlink/submodule 在写入前拒绝。先预读所有目标 blob、校验当前旧文件内容与 HEAD blob 一致，并备份所有将被覆盖/删除的旧文件到内存。
- 通过 `index.lock` 与 `HEAD.lock` 双锁、重新确认 HEAD/ref/index 未并发变化后：删除变更旧文件、仅修剪空目录、用同目录临时文件 + 原子 rename 写入目标文件；将 index 写成目标树的 v2 条目（stat 清零），最后原子更新 HEAD 为 `ref: refs/heads/<name>`。任何步骤失败尝试回滚工作树并恢复旧 index；对外来/并发锁在写入前失败并保留外来锁。**这是内存备份的严格 clean-only 切换，不是持久自动保护点；无 UI；崩溃窗口与磁盘满/回滚本身失败没有注入测试，不能宣称为完整安全写入合格。**
- 隔离 git oracle 测试：main/feature 两分支存在文件内容变化、文件删除/新增以及 `dir/a.txt` 目录 ↔ `dir` 文件转换；双向切换后 `git branch --show-current`、`git rev-parse HEAD/main/feature`、`git status --porcelain` 与文件内容全部一致，分支引用与工作树无意外变化；脏编辑、untracked、staged 均拒绝且文件/index 不改；外来 `index.lock`/`HEAD.lock` 被保留、自建锁清理，锁冲突后 main 仍完好，移除锁后切换成功。
- `core-git` 测试 **10 passed**（`git-writer-tests.txt`）、全工作区 **123 passed / 0 failed / 2 ignored**（`git-switch-workspace-tests.txt`）、严格 clippy 通过（`git-switch-clippy.txt`）。
- 未验：无 UI/影响预览/自动保护点；分支删除/重命名、含 symlink/submodule 的切换、dirty 自动保护、真正崩溃恢复、安全合并与冲突解决未做。

## G2 — Windows 历史页只读 Git 摘要 + 排除 Git 元数据（2026-12-18，PART）

- `app-win` 现在依赖共享 `core-git`（无平台分叉），在历史 overview 加载完成后通过 reducer 的 `HistoryGitProbe` 效果启动**独立异步**探测；首屏/时间线不等待 Git 状态。探测读取仓库 HEAD/工作区状态/最近提交，只更新 `HistoryGitSummary`（分支、短 HEAD、staged/unstaged/untracked/conflicted 数量、最近提交摘要）；响应沿用既有 history generation 过滤，切换/关闭历史后的过期结果丢弃。非 Git 文件夹返回 None，副标题保持原文；损坏仓库只显示只读错误行，不阻断历史；没有 Git 写入按钮。
- 历史页副标题显示“Git 仓库（只读）· 分支 main · 已暂存 1 / 未暂存 1 / 未跟踪 1 / 冲突 0 · 最近：…”，中英均有文案；只用于已有 Git 仓库，普通文件历史不出现 Git 术语。
- **安全修复**：`core-history` 扫描跳过任意层级的 `.git` 文件/目录（大小写不敏感），`load_tree` 在每次读取时过滤旧版 manifests 里的 `.git` 条目。因此旧快照即使曾捕获 `.git`，预览、恢复/合并、导出与最终比较也不会把它作为隐式目标。新增 P0 回归证明暂存/恢复只改工作区 `a.txt`，不会写/还原 `.git/config`、`.git/index`、`.git/HEAD` 或嵌套 `.git/config`；`.git` 不出现在历史列表或变化计数。
- 测试与实窗：
  - `core-state` 新增 Git 探测请求/摘要/错误更新测试；gallery 新增 `14_history_git_readonly.png`（`docs/assets/history-git-readonly.png`）并复核只读副标题未被存储占用覆盖。
  - 新增 `tests/torture/history_git_readonly_gui_windows.py`：隔离临时 Git 仓库（系统 git 仅准备/核对 fixture），有 staged/unstaged/untracked 各 1 项；真实启动 app、打开历史、等异步探测后截图。历史文件列表没有 `.git`；`live_git_01_readonly_summary.png` 可读显示“Git 仓库（只读）· 分支 main · 已暂存 1 / 未暂存 1 / 未跟踪 1 / 冲突 0 · 最近：整理夏日旅行照片”；app 运行前后 `.git/index`、`.git/HEAD` 字节与 `git status --porcelain` 完全相同，退出 0。证据 `git-readonly-live-smoke.txt`、截图 `docs/assets/history-live-git-readonly.png`。
  - 普通非 Git 文件夹整文件夹实窗 smoke 重新运行通过（`git-exclusion-regress-smoke.txt`），未出现 Git 摘要行。
- 验证：G2 初版当时全工作区 **121 passed / 0 failed / 2 ignored**；加入 G1b/G1c 后当前为 **123 passed / 0 failed / 2 ignored**（`git-ui-workspace-tests.txt`）、严格 clippy/fmt 通过（`git-ui-clippy.txt`）；P0 专项 22/22、core-history 30/30。
- 未验/限制：只读摘要异步但**不可中途取消**（线程仍完成，只在 UI 丢弃过期结果），大仓库首次扫描性能未测；此探测每 overview 加载都会运行；没有 Git 写入/预览 UI，stage/unstage/commit API 尚未接入；不支持仓库的解析错误显示为错误行；过滤 `.git` 会让名为 `.git` 的普通数据也永不被 FolioTrail 记录（有意安全取舍）；旧快照中的 `.git` 对象可能仍留到 GC 清理该快照时。

### 明确未做 / 未验（不要当成 A 完成）

- **G1 其余写入**：分支切换/删除/重命名、安全合并、冲突解决、取消与事务回滚、带预览/自动保护点的 Git 写入 UI 全流程仍未实现（stage/unstage/commit/create_branch 仅核心 API + 隔离 CLI oracle；历史页只有只读 Git 摘要行）。HG-A6 未开始。
- `.gitignore`/exclude、attributes/filter/line-ending normalization（autocrlf）、sparse/skip-worktree、index v4、reftable、alternates、SHA-256 仓库、打包 refs 中 peeled tag 的细化、submodule 内容状态、非 UTF-8 路径（当前 lossy）未支持/未测；遇到部分不支持会返回错误，不会写回。当前 worktree hash 直接读取原始内容，对带 clean filter/自动换行的真实仓库可能误报为改动，这是合并前要解决的已知缺口。
- 未做大仓库/10 万对象/大 pack/10 万项状态性能测量、恶意损坏 pack 的 fuzz/系统回归；未做 Mac 真机构建运行验证。
- 未集成到 app-win / Swift AppKit UI，未接 Git 与 File History 的并行基准；硬目标 B 无进展。

### 复现

```powershell
cargo test -p core-git -- --test-threads=1
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```


## G2b — Windows 历史页的显式 Git 暂存 UI（2026-12-18，PART）

- 已有 Git 摘要时，历史页头部新增“Git 操作…”按钮（中英 `Git actions…`，只在有 Git summary 且宽度足够时显示）；点击打开 `Git 暂存区（显式写入）` 模态框。框内显示分支与 staged/unstaged/untracked/conflicted 计数，并明确写出影响范围：只写 `.git/index`；暂存全部把未暂存与未跟踪路径加入暂存区，不提交、不改工作文件；取消全部暂存将已暂存路径重置为 HEAD 的 index 内容，工作树不动；冲突时禁用；这些写入**不建立 FolioTrail 自动保护点**，正式提交前需核对暂存内容。
- 显式按钮：`暂存全部改动`（`Effect::HistoryGitStageAll`，后台 worker 用 `core_git::Repository::status()` 取现况，再对 unstaged + untracked 的显式文件路径调用 `stage_paths`）、`取消全部暂存`（`HistoryGitUnstageAll`，对 staged 路径调用 `unstage_paths`），以及关闭/取消。Reducer 仅在对话框打开、`busy` 为空、无冲突且相应计数>0 时发 effect，并设置 `GitWriting` 忙碌态；worker 完成后重新摘要并 `HistoryOperationFinished` 关闭对话框、显示中英 toast；冲突/错误通过 toast 报告且不继续修改。上下文外（比如只读探测仍在进行）不会误触发写入。
- 实窗证据（`tests/torture/history_git_write_gui_windows.py`，隔离临时 Git 仓库，系统 git 仅用于 fixture/对照）：初始 staged a.txt、unstaged b.txt、untracked.txt；打开对话框截图 `docs/assets/history-git-write-dialog.png`，此时 index/HEAD 与 status 未变；点击“暂存全部改动”后 `git status --porcelain` 为 `M  a.txt`/`M  b.txt`/`A  untracked.txt`，`git diff --name-only` 为空，工作文件内容/HEAD 不变，摘要行更新为已暂存 3，截图 `history-git-staged-all.png`；再次打开并“取消全部暂存”后只有未暂存 working-tree 修改（` M a.txt`、` M b.txt`、`?? untracked.txt`），`git diff --cached` 为空、工作文件/HEAD 不变，截图 `history-git-unstaged-all.png`，退出 0。日志 `evidence/git-write-ui-smoke.txt`。
- 验证：全工作区 **127 passed / 0 failed / 2 ignored**（`git-write-ui-workspace-tests.txt`）、严格 clippy/fmt 通过（`git-write-ui-clippy.txt`）；core-state 24、app-win lib 10。
- 仍未完成：没有提交消息输入/commit UI、无任意文件逐项 stage/unstage、无 branch create/switch/delete UI、无安全合并/冲突逐项合并 UI、无影响预览树/持久自动保护点、无 Git 写操作 fault injection 或中途取消。核心 API 与 UI 仍分离，`.gitignore`/filters/index v4/refable 等既有缺口保持；Mac 无此 UI。**不能把本项称为完整“Git 安全写入/合并 UI”。**


## G2c — 标准 Git ignore 语义与安全暂存（2026-12-18，PART）

- 原 `collect_untracked` 只跳过 `.git`，会把忽略的未跟踪文件（如 `.env`）交给“暂存全部”。现 core-git 新增 `ignore.rs` 遍历器，按 Git 文档实现：嵌套 `.gitignore` 及相对路径、`!` 否定、目录规则 `build/`、`**`、锚定 `/`、转义空格、`.git/info/exclude`、`core.excludesFile` 全局规则、XDG sibling `ignore` 回退、`core.ignoreCase` 大小写折叠。已跟踪 index 条目永不被 ignore 过滤；`.git` 仍永不进入遍历。
- 注册表不可达且无 `ignore` crate 缓存，因此是 in-repo 保守实现并记录该事实；纯 Rust，不调用 git.exe。规则/配置读取失败（非 UTF-8、不可读、include/includeIf）返回错误，拒绝忽略依赖的未跟踪批量暂存；后续不存在回退猜测。
- `Repository::stage_all()` 先取 ignore-aware status、再取第二次 status 重验路径集合与冲突，只有稳定才调用既有 `stage_paths`；`unstage_all()` 同样先 status 再重置 staged 路径。app-win 暂存 UI worker 已改用这两个核心方法，状态/摘要/暂存共用同一语义。
- 隔离 git CLI oracle 测试：`ignore_rules_drive_untracked_status_and_stage_all_with_safe_refusal` 覆盖嵌套 ignore、否定、目录、info/exclude、global excludesFile、已跟踪 `.env` 的修改仍在 unstaged/被 stage、忽略 `.env` 不进入 status/index；stage_all 后 git diff 为空且非忽略文件均 staged、既有 staged 条目未变、HEAD/工作文件未变；写坏 `.gitignore` 为非 UTF-8 后 stage_all 拒绝且 index 字节与既有暂存完全不变。另一个隔离测试覆盖 `core.ignoreCase` 开关与 XDG `git/ignore` 回退。`cargo test -p core-git`: **13 passed**。
- 未完成/风险：仍不是成熟 `ignore` crate（无网络），高级 gitignore 边缘（复杂转义/字符类、特殊 Unicode case、include 配置、全局 ignore 其他回退）未完全覆盖；遇不可靠直接拒绝。Windows 实窗 Git 写入 smoke 是旧 fixture，未把 ignore 规则加入同一实窗；仅 CLI oracle + core 测试验证。Mac 无 UI。

## 三项晚间限定（2026-12-18）后续索引

- Git 忽略语义：见 G2c（core-git 13；全工作区 132 passed / 2 ignored；严格 clippy/fmt 通过）。
