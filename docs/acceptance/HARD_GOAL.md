# 追加硬目标验收清单 — 原生 Git 与 Arke 级日常性能

状态图例：`TODO` 未开始 / `RED` 失败回归已保存 / `GREEN` 验证通过 / `GAP` 未完成或未验。
本清单与 [P0.md](P0.md) 一并作为持久验收记录；两项硬目标不替代 P0–P3。

## 硬目标 A — 原生 Git（不改普通目录语义）

| ID | 可验证结果 | 状态 |
|---|---|---|
| HG-A1 | **两层边界**：普通目录只用 FolioTrail 自有内容寻址/快照 DAG/分支/三路合并/可撤销恢复，不调用 `git.exe`，不自动创建 `.git`；检测到已有 Git 仓库时不把历史库或索引写进仓库，只对明确发起且已确认的 Git 操作写 Git 元数据 | TODO |
| HG-A2 | **进程内 Rust Git 后端**（固定版本，优先评估 `gix`）：无外部 `git.exe` 依赖即可读取仓库状态、分支/HEAD、提交历史 DAG、文件 diff（工作区/索引/提交）；标准 `git` 仅在临时仓库中作对照 | PART：纯 Rust 只读读取器 `core-git`（loose+pack delta、index v2/v3、status/graph/diff）已通过 6 项隔离 oracle 测试；`gix` 因本机离线/registry 不可达未固定；写入/UI/性能未做，详见 GIT.md |
| HG-A3 | **安全写入能力**：暂存/取消暂存、创建提交、创建/切换分支（切换前确认且保护未提交内容）、安全合并（不静默覆盖工作树/索引，冲突必须显式决定）；任何操作先展示影响，保留自动保护点/可恢复路径 | PART：纯 Rust `stage_paths`/`unstage_paths`/`commit`、只写 ref 的 `create_branch`、**仅完全干净工作树**的 `switch_branch`（10 项 oracle 测试）；Windows 历史页有 G2b 显式“暂存全部改动/取消全部暂存”模态（只写 .git/index，弹框说明影响、成功刷新摘要，实窗 smoke 通过，core-state 24 / app-win 10）；**无 commit 消息 UI、任意逐项 stage、分支切换/创建/删除 UI、安全合并/冲突逐项 UI，无持久自动保护点/影响预览/故障注入**；详见 GIT.md G1/G1b/G1c/G2b |
| HG-A4 | **不改用户状态约束**：不擅自修改用户索引、覆盖工作树、执行仓库 hooks/config/filter 脚本或把 FolioTrail 历史库写进仓库；未支持 Git 特性只读显示并提示；恶意/损坏仓库只读失败而不写入 | TODO |
| HG-A5 | **立即性**：首屏不等待全库扫描、Git 状态、散列或缩略图；异步增量、按需、可取消、背压、限内存；陈旧的异步结果用 generation/token 丢弃；内容未受保护时 UI 不得显示“已保护” | TODO |
| HG-A6 | **真实窗口全流程**：隔离临时 Git 仓库 + 普通目录分别完成预览/历史图/暂存/提交/分支切换/安全合并/冲突；与标准 Git 对照结果一致；不改真实用户仓库 | TODO |

## 硬目标 B — 同机同盘同数据同缓存对标 Arke 稳定版

| ID | 可验证结果 | 状态 |
|---|---|---|
| HG-B1 | 固定版本/硬件/数据集/校验强度、冷热缓存、轮次与原始数据落盘；报告同机同盘同数据同缓存实测 Arke 稳定版、RustyFiles、Explorer、Finder（Win 可测项）与 FolioTrail，列出中位数、P95 和未达项；未测不得称胜出| GAP：已有 Windows 核心微基准原始数据与复现示例（docs/acceptance/PERF.md），但无 Arke/RustyFiles/Finder 同机对照、无 P95 统计；详见 PERF.md |
| HG-B2 | **启用文件历史保护与 Git 集成**后测量：Windows 冷启动到可交互、10 万项首屏与完整枚举、滚动输入 P95、搜索、切目录、后台快照、大型脏仓库状态刷新；分别列空闲、首次建库、增量三组；目标各项中位数 ≤ Arke、P95 差距 ≤10%、界面帧预算 16ms；保护成本单列，禁用功能跑分不算达标| GAP：仅测 core-history 100/1000/10000 文件微基准；未测 UI 冷启动/帧时/搜索/切目录/后台快照/脏 Git，未达目标 |
| HG-B3 | 首屏/帧预算与异步约束有可重复测量（事件到首帧、交互延迟、内存上限、陈旧结果丢弃、取消/背压）；空闲 GPU/CPU 0% 目标与真实采样区别报告 | TODO |
| HG-B4 | 安全恢复与覆盖前后完整性校验和持久化不降级；在保护开启的同一配置下复测 | TODO |
| HG-B5 | Mac 在真实 Apple Silicon 硬件独立构建/运行/测量；当前 Windows 环境无法验证的项明确记 `GAP/未验` | TODO |

## 硬目标 C — Mac 与 Windows 同等优先（Swift/AppKit 原生）

| ID | 可验证结果 | 状态 |
|---|---|---|
| HG-C1 | 共享 Rust 历史与 Git 引擎、冲突语义、事务安全策略；两端不是各自重写 | TODO |
| HG-C2 | Swift/AppKit 原生接入全套日常操作、DAG、单文件找回、方案分叉、逐项合并、撤销恢复、历史清理、Git 和内置教程；每项有入口、操作、失败恢复、测试证据 | TODO |
| HG-C3 | Finder 拖放、Quick Look、⌘ 快捷键、Retina、VoiceOver 接入 | TODO |
| HG-C4 | 双端任务对齐表覆盖上述每一行；Mac 开启保护后在同一 Mac 上独立对比 Finder 和 RustyFiles，原始数据及未达项落盘；当前 Windows 环境无真机时必须写构建/测试流程并标 `未验`，不得以 Windows 截图代替 | TODO |

## 硬目标 D — 一眼看懂的精致 DAG

| ID | 可验证结果 | 状态 |
|---|---|---|
| HG-D1 | 默认简洁时间线；展开方案图用稳定主线、圆滑分叉/汇合、克制配色和清晰层级；解决横向节点截断、大面积留白和长历史不可达 | TODO |
| HG-D2 | “现在 / 正在预览 / 还原点 / 待应用”各有文字 + 形状；选中节点高亮来路与去向 | TOPART：Windows 预览非当前时间点显示“正在查看”文字与“返回现在”按钮（中英），并排除与相邻按钮重叠；其余状态形状/选中来路去向高亮/双端覆盖未做 |
| HG-D3 | 缩放、平移、适合窗口、回到现在、折叠和定位；小图自适应、大图虚拟化 | TODO |
| HG-D4 | 普通文件历史不暴露 Git 术语；中英日常文案；双端深浅色、窄窗、中英长名、分叉合并与长历史的实际截图，遮挡/可读性检查落盘（Mac 未验不代替） | TODO |

## 硬目标 E — 双端约一分钟可交互新手练习

| ID | 可验证结果 | 状态 |
|---|---|---|
| HG-E1 | 首次打开历史轻提示；可跳过、退出、重置；帮助菜单可重玩；练习模式有明确标识，并解释未保存内容不能恢复 | TODO |
| HG-E2 | 完全隔离的示例照片目录和真实交互控件，绝不访问/改写个人文件、用户仓库或历史；引导：昨天只读预览 → 试按日期和地点两方案 → 看差异并保留两份 → 仅找回一张照片 → 撤销恢复回到现在 | TODO |
| HG-E3 | 每步一句话、一个高亮动作、即时结果、上一步和进度；支持中英、键盘和读屏 | TODO |
| HG-E4 | 自动化测试覆盖中途退出重入、成功重玩、真实目录零变动；未做真人可用性测试不得声称“新手已验证” | TODO |

## 当前阶段决定

- 不切换任务、不重启：继续先完成 P0 核心事务安全修复（P0.md `RED` → `GREEN`）。
- Git 后端与基准测量在 P0 安全门通过后开始；普通目录的 P0 安全修复是两者的共同基础，不能用性能目标为代价跳过。
- 工具/硬件/权限不足时保存未验项与可重跑脚本，继续其余可执行任务。
- 硬目标 C/D/E 与 A/B 同属发布验收；Mac 真实 AppKit 功能、Finder/RustyFiles 对标和真人新手测试在无对应硬件/人员时只标 `未验`，不得用模拟/截图冒充实测。

## 进度（2026-12-18）

- 已新增双端任务对齐表 [PARITY.md](PARITY.md)：列出 22 项用户任务的 Windows / macOS 入口、操作、失败恢复、证据与 `GAP/未验` 状态。
- P0 安全核心已 `GREEN`（当前 21 项专项故障/事务回归、29 项 core-history、109 项工作区通过、2 ignored、严格 clippy）；详见 [P0.md](P0.md)。P0.6/P0.7 的 UI 差异化、长图无障碍与 macOS AppKit 仍是明确缺口。
- P0-2 单文件找回已接：共享核心选择性投影/回滚/撤销、Windows 预览文件行入口与确认卡、隔离真实窗口 smoke 证明只还所选文件；多选 UI、Mac 入口、固定/预算等仍未完成。详见 P0.md 的 P0-2 与 PARITY.md #6。
- P0-3 固定时间点已接：GC 以 pinned 为根、删方案/清理/重开/恢复测试、Windows 预览头按钮与就地更新、实窗点击证据；预算与命名还原点仍待做（撤销/恢复/合并引用根已由 P0-4 补上）。详见 P0.md 的 P0-3 与 PARITY.md #9/#10。
- P0-4 安全清理根已补：GC 跟随 `auto_point`、`restored_from`、`merged_from`，不再静默清除现存撤销链接；测试覆盖“引用保留时 no-op、无引用孤儿可回收、pin-only 仍保留”；显式遗忘旧链接/预算入口未做。详见 P0.md 的 P0-4。
- 硬目标 A 启动：新增 `core-git` 只读 Git 读取器，纯 Rust 读取 Git 仓库状态、HEAD/refs、多父提交历史图与提交树 diff（含 packed delta），隔离 git CLI 仅作测试 oracle；未实现任何写入/UI，详见 [GIT.md](GIT.md)。`gix` 未固定（crates.io 不可达、本机无缓存），不把自研只读层宣称为 A 完成。
- P0-5 清理明确选择：默认安全引用根不变；新增显式 `gc_preview_with(true)`/`garbage_collect_with(true)` 与 Windows 清理弹层“也忘记旧撤销链接”切换（再次预览、确认后按数量清除旧链接/回收孤儿，固定点仍保留）。全工作区 117 passed / 2 ignored；真窗分支删除后回收与预算仍待验/未做。详见 P0.md。
- 硬目标 A G1 启动：`core-git` 增加纯 Rust 暂存/取消暂存/提交核心 API，使用 index.lock/ref.lock + 原子 rename、对象回读校验与严格拒绝不支持 index；隔离 git oracle 验证 diff/parent/summary/`git fsck --strict` 和失败保留外来锁/index/ref。仍无 Git UI、影响预览/自动保护点、分支切换与安全合并；工作区 119 passed / 2 ignored。详见 GIT.md。
- 硬目标 A G2：Windows 历史页已接独立异步、generation 丢弃的只读 Git 摘要（分支/状态计数/最近提交），普通目录不显示；`core-history` 扫描与旧 manifest 读取均排除 `.git`，实窗证明不写 index/HEAD 且历史不包含 `.git`；工作区 121 passed / 2 ignored。仍无 Git 写入 UI、影响预览/保护点、分支切换/合并；详见 GIT.md。
- 硬目标 A G1b：`core-git::create_branch` 通过 ref 锁创建分支但不切换 HEAD/不改 index/工作树；非法/重名/外来锁都被拒绝并用隔离 git 验证。全工作区 122 passed / 2 ignored；分支切换/合并与写入 UI 仍未做。
- 硬目标 A G1c：`core-git::switch_branch` 仅从完全干净状态切换，双锁 + 原子文件替换 + 内存备份/回滚；隔离 git 测试覆盖目录↔文件转换与脏/锁拒绝；全工作区 123 passed / 2 ignored。无 UI/持久保护点、崩溃注入/安全合并未做，不把 clean-only 当完整 A3；详见 GIT.md。
- 硬目标 A（原生 Git）、B（Arke 基准）、C（Mac 真机原生接入）、D（精美 DAG）、E（内置新手练习）尚未开始实际实现，不因 P0 安全绿灯而改标通过。
- 硬目标 D 局部：Windows 历史预览新增“正在查看”文字与真实可点击的“返回现在”按钮（core-state 选择/加载回归 + app-win hit-test + gallery 重渲染）；未达到精美 DAG 硬目标（无缩放/平移/折叠/虚拟化、截断留白未解、Mac 缺）。全工作区 125 passed / 2 ignored。
- 硬目标 B 基线：新增隔离 `history_perf` example 与核心微基准（100/1000/10000 文件，Windows，release）。定位到未变对象也写临时文件并 fsync 的开销并优化为校验后复用；1000 文件未变同步约 1905→378 ms、计划 4146→605 ms、恢复 16562→1022 ms；但 10000 文件未变同步 ~26.9s、首快照 ~45.7s 仍远不达标，无 Arke对比与 UI/Mac 数据。详见 PERF.md，目标保持 GAP。
- 硬目标 B 二轮：增加会话内已验证对象缓存与栈哈希缓冲；1000 文件 3 样本中位未变同步 308ms、plan 546ms、apply 1048ms；10000 文件两次样本波动大（未变同步 3.7–21.0s、首快照 20.5–84.3s），不能宣称稳定改善或达标。P0 安全测试保持通过；无 Arke/UI/Mac 实测。详见 PERF.md。
- 硬目标 A G2b：历史页 Git 摘要旁新增显式“Git 操作…”→“Git 暂存区（显式写入）”模态，提供“暂存全部改动/取消全部暂存”，明确只写 `.git/index`、不提交/不改工作文件、冲突禁用、不建立 FolioTrail 自动保护点。后台 worker 调 core-git stage_paths/unstage_paths，成功刷新摘要并 toast；隔离实窗 smoke 验证 stage-all → 3 项已暂存、unstage-all → 仅工作树修改且 `git diff --cached` 为空、HEAD/工作文件不变。全工作区 127 passed / 2 ignored。仍是部分 UI；commit/branch/合并/冲突 UI 未做。
