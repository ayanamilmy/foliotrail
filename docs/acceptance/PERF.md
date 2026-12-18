# 性能基线（硬目标 B 的起点，GAP，不达标）

状态：只有 Windows 本机、隔离临时目录上的 **core-history 微基准**；没有 Arke/RustyFiles/Finder 对照，没有 UI 冷启动/帧时/输入/搜索/目录切换/后台快照/脏 Git 仓库数据，也没有 Mac。**不得把本页数字宣称为 Arke 达标。**

## 方法与边界

- 命令：`cargo run --release -p core-history --example history_perf -- <out.json> <files> <iterations>`
- 代码：`crates/core-history/examples/history_perf.rs`。每次样本用 `tempfile::tempdir()` 新建独立 watched 与 history 目录；生成 `folder-000..099` 共 100 个子目录和 N 个约 16B 的文本文件；不留任何个人路径、不使用个人配置。
- 计时（毫秒，`Instant`）：`HistoryStore::open`；`ensure_initial` 首次快照；同一 store 上 `record()` 对未变文件夹同步；只改 1 个文件后 `record()`；`plan_restore`；`execute_restore_plan`（整文件夹，仅 1 个文件差异）；另记恢复后历史库磁盘占用。
- 环境：当前 Windows x64 环境，release 优化构建，2026-12-18；未记录 CPU 型号、磁盘队列/AV 状态、温控与系统负载。样本数仅 1–2（原始 JSON 在 `docs/acceptance/evidence/history-perf-*.json`），没有统计意义上的 P50/P95，不能与 Arke 宣称比较。
- 基准中断言：未变同步不得创建快照；修改后必须创建；恢复必须生成快照。每次样本结束后 TempDir 清理。

## 原始结果（毫秒；越小越好）

| 文件数（样本数） | 版本 | open | 首次快照 | 未变同步 | 1 文件增量 | plan restore | restore apply | 恢复后历史磁盘 |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 100（2） | 优化前：样本范围 | 10.1–23.5 | 253.7–327.9 | 173.3–246.2 | 194.8–242.4 | 219.8–228.6 | 452.8–522.9 | 1,590,362 B |
| 100（2） | 优化后：样本范围 | 8.8–10.0 | 239.5–246.4 | 45.1–46.2 | 47.1–47.7 | 63.1–66.6 | 133.4–141.7 | 1,590,362 B |
| 1000（1） | 优化前 | 9.95 | 2103.4 | 1905.5 | 2039.1 | 4146.3 | 16562.3 | 1,601,162 B |
| 1000（1） | 优化后 | 9.53 | 2289.7 | 378.2 | 329.6 | 604.7 | 1022.2 | 1,601,162 B |
| 10000（1） | 优化后 | 15.53 | 45660.3 | 26897.9 | 20983.1 | 64096.0 | 55536.9 | 19,548,050 B |

- 优化前=对象库每次调用都为文件创建并 `sync_all` 临时对象（即使对象已存在），再重新校验旧对象；优化后 `store_file_object` 先对源文件流式哈希，再校验并复用已有对象，只有缺失/损坏对象才写临时对象并同步。仍完整校验对象 SHA-256、P0 严格双读/稳定检查不变；30 项 core-history、全工作区 125 项测试、严格 clippy 通过。
- 直接可见：1000 文件未变同步约 **1905→378 ms**，增量记录 **2039→330 ms**，计划 **4146→605 ms**，应用 **16562→1022 ms**；100 文件同类改善约 4–5 倍。首次快照没有改善（仍要为每个新文件写+同步对象，1000 样本首次反而更慢 2.1→2.3s，属单样本/环境波动，不宣称改善）。
- **当前与硬目标 B 差距明显**：1 万文件未变同步约 26.9 秒，单单生成首次快照约 45.7 秒，计划恢复约 64 秒，远未达到“首屏不等待全扫描/哈希”、Arke 同级或 16ms 帧预算。P0 的禁止 stat-cache 安全要求仍在，如何在不牺牲同大小/mtime 安全下做增量/并行/按需与预算，是后续工作。
- 未测：10 万文件、100k 首屏/枚举、滚动输入 P95、搜索、切目录、后台快照、脏 Git 仓库状态刷新、保护成本、冷启动到可交互（这是核心 API 调用而非 UI 事件）、内存上限、取消/背压/陈旧结果丢弃、Arke/RustyFiles/Finder 对比、Mac 真机独立实测。

## 证据

- 优化前 100：`evidence/history-perf-before-100.json`；1000：`history-perf-before-1000.json`。
- 优化后 100：`history-perf-after-100.json`；1000：`history-perf-after-1000.json`；10000：`history-perf-after-10000.json`。
- 测试/静态检查：`return-now-workspace-tests.txt`（125 passed / 2 ignored，优化后）、`return-now-clippy.txt`。
- 复现：`cargo run --release -p core-history --example history_perf -- docs/acceptance/evidence/history-perf-rerun.json 1000 1`。

后续任何性能结论须保留样本原始数据、环境、次数、未达项；在拿到真实 Arke 稳定版与对应数据/缓存之前，状态保持 `GAP`。

## 第二轮：万文件同步瓶颈分析与同条件复测（2026-12-18）

### 发现与改动

- 用 benchmark 增加 raw I/O/identity/metadata 计时后，1000 文件样本的原始读取约 52 ms、metadata 约 26 ms、平台文件身份查询约 30 ms；主要额外开销来自**每个未变文件都重新读取并哈希内容对象做校验**，以及每次哈希在堆上分配 128 KiB 缓冲。真实源文件每次必须重新读取并 SHA-256（P0 同大小同 mtime 改写回归的原因，不能按 mtime/size 跳过）。
- 改动 1：`hash_file_path` 与 `store_file_object` 使用 64 KiB 栈缓冲，避免每文件堆分配。
- 改动 2：`HistoryStore` 持有本次打开会话内已验证对象的集合；同一次会话里未变且对象命中的文件不再重复读取内容对象。**恢复计划/执行、导出等安全边界仍调用独立的 `verify_blob_file` 重新哈希对象**；对象缺失/损坏时仍拒绝并进入既有保护逻辑。重新打开 store 后缓存为空，首次扫描仍校验对象。测试（含坏对象、同大小/mtime 改写、选择/恢复回滚）保持通过。
- 未改变：持久化格式/内容寻址、真实源文件内容核验、稳定身份/前后元数据检查、事务安全、误删回归、恢复计划/执行资产校验。

### 复测结果（同命令、同 fixture 分布，Windows release，临时目录）

- 100 文件，3 个新样本：open 中位 10.9 ms、首次快照 248.5 ms、未变同步 37.6 ms、1 文件增量 44.2 ms、plan restore 59.7 ms、restore apply 121.9 ms。
- 1000 文件，3 个新样本：open 11.4 ms、首次快照 2197.7 ms、未变同步 **308.0 ms**、增量 **305.7 ms**、plan **545.6 ms**、restore apply **1047.5 ms**。相较最初基线（未变 1905.5 ms / plan 4146.3 ms / restore 16562.3 ms），本轮同规模复测仍未达到 Arke 目标，但同步/恢复延迟大幅下降。
- 10000 文件，本轮 2 个独立样本（各 1 次，存在明显环境波动）：首次快照 20.5–84.3 s、未变同步 3.7–21.0 s（第二次 warm 2.9–23.6 s）、增量 2.5–2.9 s、plan restore 5.4–6.3 s、restore apply 9.7–10.8 s、open 15.8–27.3 ms。之前相邻样本还出现 4.5 s 的未变同步；同条件运行间波动达到数倍，不能选一个最漂亮样本当作稳定结论。超过 1000 文件后的放大与磁盘/AV/系统负载关系仍需隔离环境/多轮测量。
- raw 阶段（10000 文件）：读取 0.58–0.77 s、metadata 0.29–0.38 s、身份查询 0.33–0.45 s；未变同步仍高于这些相位之和，说明完整校验、对象/目录结构与系统抖动都有贡献。
- 仍未达：首快照每新对象写临时文件 + `sync_all` 的持久化成本（10000 文件样本 20–84 s）尚未优化；没有 10 万文件、UI 冷启动/滚动/搜索/切目录/后台快照/脏 Git 仓库测量、无 Arke/RustyFiles/Finder 对比、无 Mac。不能声称目标达标。

### 本轮证据

- `evidence/history-perf-final-100.json`（3 样本）、`history-perf-final-1000.json`（3 样本）、`history-perf-final-10000.json` 与 `history-perf-final-10000-sample2.json`（各 1 样本，后者对应波动较高的一次）、`history-perf-final-*.log` 原始复现输出见工作目录（如需持久化可重跑相同命令）。
- 测试/静态检查：`perf-cache-workspace-tests.txt`（125 passed / 0 ignored 失败，2 个已有 ignored）、`perf-cache-clippy.txt`、core-history 30 项全通过。
- 命令不变：`cargo run --release -p core-history --example history_perf -- <out.json> <files> <iterations>`。
