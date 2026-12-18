# 双端任务对齐表（Windows / macOS）

状态：`GREEN` 有本机实测证据；`PART` 部分实现/只有核心或单元证据；`GAP` 明确缺入口或实现；`未验` 当前 Windows 环境无 Mac 真机或未做人测，不能声称通过。
共享边界：历史 DAG、对象库、事务、冲突和安全策略在 Rust 共享 crate；原生壳只做入口、呈现、系统能力和平台测试。详细硬目标见 [HARD_GOAL.md](HARD_GOAL.md)。

| # | 用户任务 | 两端必须具备的入口 → 操作 | 失败恢复 | Windows（入口/操作/证据） | macOS（Swift/AppKit 入口/操作/证据） |
|---|---|---|---|---|---|
| 1 | 打开文件历史 | 工具栏/菜单打开当前文件夹历史 → 时间线/空状态 | 打不开时说明原因，不阻塞文件浏览 | `PART`：历史按钮与时间线已有；`tests/torture/history_gui_windows.py` 实窗截图 | `GAP/未验`：AppKit 入口未接，仅 ffi-mac 核心查询 |
| 2 | 只读预览旧版本 | 选中任一时间点 → 文件列表，不落盘；单击文件行只打开“只找回所选文件”确认卡，未确认不动磁盘 | 缺对象/越界显示错误，绝不改动现版 | `PART`：列表预览、文件行单入口与真窗单文件 smoke 已有；普通图片缩略/Quick Look 未接 | `GAP/未验`：Quick Look/AppKit 列表未接 |
| 3 | 影响预览与安全检查 | 选目标 → 确认卡列出增/删/改/改名/未知/空间/备份位置 → 确认或另存；单文件卡只列所选路径 | 计划过期自动刷新并再确认；未知保真/空间不足禁用替换，只允许另存 | `PART`：P0.4 空间/未知/token/另存 + 单文件卡已做；`p0-green-focused.txt` 20 项、整文件夹与单文件实窗 smoke；另存路径目前自动写入历史库 | `GAP/未验`：共享 core 已编译，AppKit 对话框/路径选择未接 |
| 4 | 整文件夹恢复 | 从影响卡确认 → 先保存自动还原点，逐项日志应用，回读验证 | 失败只回滚本事务拥有且未变步骤；保留备份并进入恢复决定 | `PART`：核心事务/恢复 UI 已做，`p0-green-focused.txt`；原生实窗基本流程 smoke | `GAP/未验`：未接原生入口 |
| 5 | 撤销恢复 | 恢复后对自动还原点再做一次影响预览并恢复 | 同 #4；恢复本身可再撤销 | `PART`：核心与 smoke 的恢复→撤销通过 | `GAP/未验` |
| 6 | 单文件找回 | 预览文件列表单击文件 → 只找回所选文件确认卡（仅影响路径/差异/空间）→ 确认；目录双击进入、不误触恢复 | 目录选择或父路径文件/文件夹冲突明确拒绝且零写；确认前任意文件变化拒绝并重预览；范围外未知元数据不阻断、所选未知项阻断 | `PART`：核心多选投影/单文件恢复+撤销、Windows 入口/确认卡、零写冲突测试、隔离实窗单文件恢复通过（只还 report，新文件/未选旧文件不动）；`p0-green-live-single-file.txt` 与 `history-live-single-file-*.png`；多选 UI/差异行入口与 Mac 仍缺 | `GAP/未验` |
| 7 | 方案分叉 | 从任一时间点新建/命名分支 → 试排/保存 | 名称冲突、无变化、写入失败有说明且不丢现版 | `PART`：核心 DAG/分支已有，历史 UI 名为“整理方案”；命名/试排完整流程待做 | `GAP/未验`：仅 ffi 查询 |
| 8 | 逐项合并 | 两方案影响预览 → 逐文件保留当前/采用对方/自定义；冲突明确 | 策略不满足时不写；token 过期再预览；崩溃按事务回滚 | `PART`：核心三路合并/冲突策略与 token 已接；尚非逐项 UI | `GAP/未验` |
| 9 | 还原点与固定 | 创建还原点；预览头点击 `☆ 固定`/`★ 已固定` 切换时间点固定状态；清理时固定点及其来路保留 | 固定写入失败 toast 报错且不改前态；待恢复/忙碌时拒绝切换；已固定点删方案+清理+重开后仍可恢复 | `PART`：核心 pin/GC 根/重开/恢复测试、Windows 按钮/就地状态/实窗点击与截图通过；命名还原点、取消固定回收实窗、预算未做 | `GAP/未验` |
| 10 | 历史清理 | 清理预览 → 显示可回收空间/受影响项 → 确认；固定点、撤销/恢复/合并引用默认作为保留根；可明确切换“也忘记旧撤销链接” → 重新预览 → 确认 | pending/恢复中/备份引用必须阻止；失败保留对象；默认清理不静默断撤销链接；只有明确切换后才清除旧链接并按预览数量回收 | `PART`：清理预览/执行、P0 pending 阻断、固定点与引用根、核心/ reducer 的明确遗忘模式（提示当前文件不变/旧撤销失效/固定点保留）已做；Windows 清理弹层 toggle 已接（合成图 `history-gc-forget-links.png`）；真窗删分支后回收、预算提示仍未验 | `GAP/未验` |
| 11 | 存储预算/剩余空间 | 设置预算与提醒；预览需求；空间不足只另存 | 不越过预算、不悄悄删除唯一副本 | `PART`：恢复前空间实测/测试已做；预算 UI 未做 | `GAP/未验` |
| 12 | 精美可读 DAG | 默认简洁时间线；展开方案图；缩放/平移/适合窗口/回到现在/折叠/定位；长图虚拟化 | 损坏循环/缺祖先降级到安全时间线并说明 | `GAP`：现有时间线/分支图是基线，未达硬目标 D；无 1 万节点实窗证据 | `GAP/未验` |
| 13 | DAG 语义状态 | 现在/正在预览/还原点/待应用分别有文字+形状；选中连亮来路去向；普通历史不露 Git 术语 | 状态不可判定时用文字说明，不只靠颜色 | `PART`：Windows 预览非当前状态显示“正在查看”文字与可点击“返回现在”按钮（core-state/hit-test/gallery 证据），当前显示当前位置；其余状态形状、来路去向高亮未做 | `GAP/未验` |
| 14 | 深浅色/窄窗/长名/无障碍 | 中英长名不遮挡；深浅色；窄窗；键盘；读屏 | 缩放/高对比/长文截断可展开 | `PART`：已有深浅色 11→12 张合成图；新恢复决定图为 `12_history_recovery_decision.png`；窄窗/长名全矩阵未测 | `GAP/未验`：无 AppKit 截图 |
| 15 | 一分钟新手练习 | 首次轻提示 → 可跳过/退出/重置/帮助重玩；隔离示例照片，真实控件：昨天预览 → 日期/地点两方案 → 差异并保留两份 → 仅找回一张 → 撤销回现在；每步一句、一个高亮动作、即时结果、上一步/进度；练习标识与未保存说明；中英键盘读屏 | 中途退出重入；重置；真实目录零变动；未做人测不说“新手已验证” | `GAP`：未开始；实窗 smoke 仅用隔离临时目录，可复用框架 | `GAP/未验` |
| 16 | Finder 拖放 / Windows 拖放 | 系统文件拖入拖出，拖放只走授权路径 | 取消/无权限/跨卷失败保留原项 | `PART`：Windows 主文件管理器有 OLE 拖放，历史页未接；无专门证据 | `GAP/未验`：NSFilePromise/NSDragging 未接 |
| 17 | Quick Look / 系统预览 | 空格/快速预览只读；Esc 回到历史不动文件 | 缺内容/不支持格式显示只读错误 | `GAP`：Windows 仅文件列表/无预览 | `GAP/未验` |
| 18 | ⌘ 快捷键 | 两端对应快捷键：预览、返回现在、确认、取消、撤销、搜索 | 焦点在输入框或忙碌时屏蔽 | `PART`：Windows 有部分键盘关闭/取消；未系统化 | `GAP/未验`：无 Menu/Commands |
| 19 | Retina / 高 DPI | 原生缩放；1x/1.5x/2x 清晰不截字 | 缩放后重排、命中框一致 | `PART`：合成图 1x 与 1.5x 有证据；实窗 HiDPI 未测 | `GAP/未验` |
| 20 | VoiceOver / UIA 读屏 | 可聚焦控件名称、角色、状态；焦点顺序；快捷键可达 | 读屏下失败提示有文字 | `GAP`：未见 UIA 树测试 | `GAP/未验`：NSAccessibility 未接 |
| 21 | 原生 Git（硬目标 A） | 已有 Git 仓库：真实 Rust 后端状态/历史图/差异/暂存/提交/创建分支/干净状态切换/安全合并；普通目录保持自有 DAG，无 `.git`、无 `git.exe` | 不支持的功能只读；不改索引/工作树；冲突不静默覆盖；锁冲突/不支持 index 特性先拒绝，写失败保留 index/ref；dirty/untracked/conflict 拒绝切换 | `PART`：纯 Rust 只读 `core-git` + G1 `stage_paths`/`unstage_paths`/`commit` + G1b `create_branch` + G1c clean-only `switch_branch`（10 项隔离 oracle 测试）；Windows 历史页有异步只读 Git 摘要、G2b 显式“暂存全部改动/取消全部暂存”模态（已实窗验证只写 .git/index、摘要刷新、工作树/HEAD 不变）；`core-history` 不采集/恢复 `.git`；**无 commit 消息 UI、逐项暂存、分支创建/切换/删除 UI、安全合并/冲突 UI，无持久自动保护点/影响预览/Git 写故障注入**；`gix` 未固定；详见 GIT.md | `GAP/未验`：无 AppKit 入口与 Mac 真机证据；Git 写入仅 stage-all/unstage-all |
| 22 | Arke 级性能（硬目标 B） | 同机同盘同数据同缓存启用历史+Git，冷启动/10 万项/滚动输入/搜索/切目录/后台快照/脏仓库状态；空闲/首建/增量三组 | 首屏不等待全扫描/Git/哈希/缩略图；取消/丢弃过期结果/有界内存；未达项如实报告 | `PART/GAP`：新增隔离 `core-history` 微基准与原始数据（Windows release；100/1000/10000 文件）；优化重复对象临时写入+fsync，1000 文件未变同步约 1905→378 ms、计划 4146→605 ms、恢复 16562→1022 ms；但 10000 文件未变同步 ~26.9s、首快照 ~45.7s，远未达标；无 UI 冷启动/帧时/10 万项/搜索/切目录/后台快照/脏 Git 数据、无 Arke对比；详见 PERF.md | `GAP/未验`：无 Mac 真机独立实测 |

## 证据与诚实边界

- Windows 已保存：`docs/acceptance/evidence/p0-red-initial.txt`（5 个初始自然失败）、`p0-red-expanded.txt`（扩展故障回归起点）、`p0-green-focused.txt`（21 项 P0 回归）、`p0-green-core-history.txt`（29 项核心全通过）、`gc-forget-workspace-tests.txt`（117 passed / 0 failed / 2 ignored，含 core-git 6 项）、`gc-forget-clippy.txt`、`p0-green-live-smoke.txt`、`p0-green-live-single-file.txt`、`p0-green-live-pin.txt`、`gc-forget-live-smoke.txt`；实窗最终确认卡见 `docs/assets/history-live-restore-impact.png`，单文件计划/结果见 `docs/assets/history-live-single-file-plan.png` 与 `docs/assets/history-live-single-file-result.png`，固定点见 `docs/assets/history-live-pin-point.png`，清理遗忘链接弹层见 `docs/assets/history-gc-forget-links.png`。
- 合成图只能验证绘制布局，不是原生实窗或 Mac 真机证据；Mac 当前无 Xcode/Swift 真机构建证据，不能以 Windows 截图替代。
- 新手练习未做真人可用性测试：不得在 README/验收中写“新手已验证”。
- 后续每次完成一项须更新本表对应两列与证据路径；未达项保持 `GAP/未验`。
- P0-4 后：GC 可达图已包含固定点、父链、`auto_point`、`restored_from`、`merged_from`；旧“清理会断撤销链接”的限制已由核心测试覆盖，但缺少显式遗忘链接的用户入口（阻止更多可回收空间）。详见 P0.md。
- 硬目标 A G0：`core-git` 只读读取器与隔离 `git` oracle 测试（`docs/acceptance/evidence/git-reader-tests.txt`，6 passed；工作区 115 passed / 0 failed / 2 ignored）；只证明读取与不写 index/HEAD，不是完整 Git 验收。详见 [GIT.md](GIT.md)。
- P0-5 后：安全 GC 默认不变，新增用户明确选择的 `gc_preview_with(true)`/`garbage_collect_with(true)` 与 Windows 清理弹层“也忘记旧撤销链接”切换；当前工作区 117 passed / 2 ignored，固定点仍受保护。详见 P0.md。
- 硬目标 A G1：`core-git` 新增纯 Rust 显式暂存/取消暂存/提交核心 API，隔离 git oracle 8 项通过、全工作区 119 passed / 2 ignored；仍无 Git UI/安全分支切换/合并/冲突处理。详见 [GIT.md](GIT.md)。
- 硬目标 A G2：Windows 历史页已接只读 Git 摘要（独立异步、generation 丢弃旧结果）；普通文件夹不显示；`core-history` 排除 `.git`，旧 manifest 读取也过滤；隔离 Git 仓库实窗截图与 index/HEAD 不变证据 `git-readonly-live-smoke.txt`、`docs/assets/history-live-git-readonly.png`；当前全工作区 121 passed / 2 ignored。
- 硬目标 A G1b：`core-git::create_branch` 仅写 ref 锁/原子 rename 创建分支（不改 HEAD/index/工作树），隔离 git 测试 9 项通过；工作区 122 passed / 2 ignored；仍无分支切换/合并和 Git 写入 UI。
- 硬目标 A G1c：`core-git::switch_branch` 仅完全干净状态，双锁 + 文件原子替换 + 内存备份/回滚；隔离 git 验证双向切换、目录↔文件转换及脏/untracked/staged/外锁拒绝；core-git 10 passed、全工作区 123 passed / 2 ignored；无 UI/持久保护点/崩溃注入/安全合并。
- 硬目标 D 局部：Windows 预览“正在查看”文字 + “返回现在”按钮已接/已测，gallery 重渲染；仍不满足精美 DAG 硬目标。详见 P0.md P0-5c。
- 硬目标 B 起点：`history_perf` 微基准与原始 JSON（`history-perf-*.json`）、`PERF.md`；优化后 1000 文件未变同步 1905→378ms 但仍远未达 Arke 级目标。
- 硬目标 A G2b：Windows Git 显式暂存 UI（stage-all/unstage-all）通过真实窗口 smoke；core-state 24/app-win 10，全工作区 127 passed；仍无 commit/分支/合并/冲突 UI，不是完整 A3。
